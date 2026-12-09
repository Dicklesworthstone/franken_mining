//! Determinism: BitwisePortable
//! As-built survey epochs, gridded surface-to-surface cut/fill volume with interval enclosures,
//! closed-mesh divergence-theorem volume (`V = (1/6) sum v0 . (v1 x v2)`), and explicit
//! swell/bulking conversion (`BD-254`, plan §16.2).
//!
//! Hard boundaries:
//! - `execution_authorized`, `reserve_disclosure_claim`, and `regulatory_compliance_claim` are
//!   permanently `false` (`INV-002`, `INV-011`).
//! - Survey epoch ordering validates monotonic `physical_valid_time` (`QuadTemporalStamp`).
//! - Open (non-watertight) meshes are refused with `FMINE-REF-109` rather than producing silent
//!   garbage divergence-theorem volumes.

use std::collections::BTreeMap;

use fmine_core::codec::Encoder;
use fmine_core::det::sqrt;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_time::QuadTemporalStamp;
use fmine_units::{Dry, Length, Mass, Neutral, Qty, Volume};

use crate::{AreaM2, BankDensity, BankVolume, LooseDensity, LooseVolume};

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

fn check_pos(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v <= 0.0 {
        return Err(domain_err(format!(
            "fmine-ops::asbuilt: {field} ({v}) must be finite and strictly positive"
        )));
    }
    Ok(())
}

fn check_nonneg(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v < 0.0 {
        return Err(domain_err(format!(
            "fmine-ops::asbuilt: {field} ({v}) must be finite and non-negative"
        )));
    }
    Ok(())
}

/// Registered regular-grid Digital Terrain Model (DTM) survey epoch (`BD-254`, plan §16.2).
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceDtmEpoch {
    pub epoch_id: String,
    pub stamp: QuadTemporalStamp,
    pub nx: usize,
    pub ny: usize,
    pub cell_dx_m: Qty<Length>,
    pub cell_dy_m: Qty<Length>,
    /// Row-major cell elevations `z(x, y)` in metres (length `nx * ny`).
    pub elevations_m: Vec<Qty<Length>>,
    /// Per-cell 1-sigma vertical registration uncertainty in metres (length `nx * ny`).
    pub vertical_sigma_m: Vec<Qty<Length>>,
}

/// Request to compute surface-to-surface cut and fill volumes between two aligned DTM epochs.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceVolumeInput {
    pub polygon_id: String,
    pub prior_epoch: SurfaceDtmEpoch,
    pub current_epoch: SurfaceDtmEpoch,
    /// Half-width multiplier `k` for interval enclosure (e.g. `2.0` for ~95% correlated bound).
    pub enclosure_sigma_multiplier: Qty<Neutral>,
}

/// Surface-to-surface cut/fill volume with independent-cell quadrature std AND correlated
/// worst-case interval enclosure (`BD-254`, plan §16.2).
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceVolumeReport {
    pub polygon_id: String,
    pub prior_epoch_id: String,
    pub current_epoch_id: String,
    pub cell_count: usize,
    pub total_area_m2: Qty<AreaM2>,
    /// Nominal excavated (cut) volume where `z_prior > z_current` (m^3).
    pub cut_volume_nominal_m3: Qty<Volume>,
    /// Lower bound of cut-volume interval enclosure under correlated vertical uncertainty (m^3).
    pub cut_volume_min_m3: Qty<Volume>,
    /// Upper bound of cut-volume interval enclosure under correlated vertical uncertainty (m^3).
    pub cut_volume_max_m3: Qty<Volume>,
    /// Nominal deposited (fill) volume where `z_current > z_prior` (m^3).
    pub fill_volume_nominal_m3: Qty<Volume>,
    /// Net volume change `cut - fill` (positive = net excavation, m^3).
    pub net_excavation_m3: Qty<Volume>,
    /// Independent-cell quadrature 1-sigma volume uncertainty (m^3).
    pub independent_volume_sigma_m3: Qty<Volume>,
    pub digest_hex: String,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

fn validate_epoch(ep: &SurfaceDtmEpoch, label: &str) -> Result<(), Refusal> {
    if ep.epoch_id.trim().is_empty() {
        return Err(domain_err(format!(
            "fmine-ops::asbuilt: {label}.epoch_id must be non-empty"
        )));
    }
    if ep.nx == 0 || ep.ny == 0 {
        return Err(domain_err(format!(
            "fmine-ops::asbuilt: {label} grid dimensions must be non-zero"
        )));
    }
    check_pos(ep.cell_dx_m.value(), &format!("{label}.cell_dx_m"))?;
    check_pos(ep.cell_dy_m.value(), &format!("{label}.cell_dy_m"))?;
    let expected = ep
        .nx
        .checked_mul(ep.ny)
        .ok_or_else(|| domain_err("fmine-ops::asbuilt: grid size overflow"))?;
    if ep.elevations_m.len() != expected || ep.vertical_sigma_m.len() != expected {
        return Err(domain_err(format!(
            "fmine-ops::asbuilt: {label} elevation/sigma vectors must have length nx*ny = {expected}"
        )));
    }
    for &z in &ep.elevations_m {
        if !z.value().is_finite() {
            return Err(domain_err(format!(
                "fmine-ops::asbuilt: {label} contains non-finite elevation"
            )));
        }
    }
    for &s in &ep.vertical_sigma_m {
        check_nonneg(s.value(), &format!("{label}.vertical_sigma_m"))?;
    }
    Ok(())
}

/// Compute surface-to-surface cut/fill volumes and interval enclosures between two DTM epochs.
pub fn evaluate_surface_to_surface_volume(
    input: &SurfaceVolumeInput,
) -> Result<SurfaceVolumeReport, Refusal> {
    if input.polygon_id.trim().is_empty() {
        return Err(domain_err(
            "fmine-ops::asbuilt: polygon_id must be non-empty",
        ));
    }
    validate_epoch(&input.prior_epoch, "prior_epoch")?;
    validate_epoch(&input.current_epoch, "current_epoch")?;
    let k = input.enclosure_sigma_multiplier.value();
    check_nonneg(k, "enclosure_sigma_multiplier")?;
    if input.prior_epoch.nx != input.current_epoch.nx
        || input.prior_epoch.ny != input.current_epoch.ny
        || (input.prior_epoch.cell_dx_m.value() - input.current_epoch.cell_dx_m.value()).abs()
            > 1e-12
        || (input.prior_epoch.cell_dy_m.value() - input.current_epoch.cell_dy_m.value()).abs()
            > 1e-12
    {
        return Err(Refusal::new(
            RefusalCode::SupportMismatch102,
            "fmine-ops::asbuilt: prior and current DTM epochs must share identical grid support",
        ));
    }
    if input.current_epoch.stamp.physical_valid_time().start_ns
        < input.prior_epoch.stamp.physical_valid_time().start_ns
    {
        return Err(domain_err(
            "fmine-ops::asbuilt: current_epoch physical_valid_time precedes prior_epoch",
        ));
    }

    let cell_area = input.prior_epoch.cell_dx_m.value() * input.prior_epoch.cell_dy_m.value();
    let n = input.prior_epoch.elevations_m.len();

    let mut cut_nom = 0.0_f64;
    let mut cut_min = 0.0_f64;
    let mut cut_max = 0.0_f64;
    let mut fill_nom = 0.0_f64;
    let mut sum_var = 0.0_f64;

    for i in 0..n {
        let dz =
            input.prior_epoch.elevations_m[i].value() - input.current_epoch.elevations_m[i].value();
        let s0 = input.prior_epoch.vertical_sigma_m[i].value();
        let s1 = input.current_epoch.vertical_sigma_m[i].value();
        let combined_sigma = sqrt(s0 * s0 + s1 * s1);
        let half_band = k * combined_sigma;

        if dz > 0.0 {
            cut_nom += dz * cell_area;
        } else {
            fill_nom += (-dz) * cell_area;
        }
        cut_min += (dz - half_band).max(0.0) * cell_area;
        cut_max += (dz + half_band).max(0.0) * cell_area;
        sum_var += (combined_sigma * cell_area) * (combined_sigma * cell_area);
    }

    let net_excavation_m3 = cut_nom - fill_nom;
    let independent_volume_sigma_m3 = sqrt(sum_var);

    let mut enc = Encoder::new_frame(*b"SURV", 1);
    enc.put_str(&input.polygon_id);
    enc.put_str(&input.prior_epoch.epoch_id);
    enc.put_str(&input.current_epoch.epoch_id);
    enc.put_u64(cut_nom.to_bits());
    enc.put_u64(fill_nom.to_bits());
    enc.put_u64(cut_min.to_bits());
    enc.put_u64(cut_max.to_bits());
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(SurfaceVolumeReport {
        polygon_id: input.polygon_id.clone(),
        prior_epoch_id: input.prior_epoch.epoch_id.clone(),
        current_epoch_id: input.current_epoch.epoch_id.clone(),
        cell_count: n,
        total_area_m2: Qty::new((n as f64) * cell_area),
        cut_volume_nominal_m3: Qty::new(cut_nom),
        cut_volume_min_m3: Qty::new(cut_min),
        cut_volume_max_m3: Qty::new(cut_max),
        fill_volume_nominal_m3: Qty::new(fill_nom),
        net_excavation_m3: Qty::new(net_excavation_m3),
        independent_volume_sigma_m3: Qty::new(independent_volume_sigma_m3),
        digest_hex,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// 3D vertex `(x, y, z)` in local mine metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point3D {
    pub x_m: Qty<Length>,
    pub y_m: Qty<Length>,
    pub z_m: Qty<Length>,
}

/// Triangle face referencing vertex indices with outward counter-clockwise winding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TriFace {
    pub i0: usize,
    pub i1: usize,
    pub i2: usize,
}

/// Input closed triangulated mesh for divergence-theorem solid volume (CMS / stope / bench solid).
#[derive(Debug, Clone, PartialEq)]
pub struct ClosedMeshVolumeInput {
    pub solid_id: String,
    pub vertices: Vec<Point3D>,
    pub faces: Vec<TriFace>,
}

/// Divergence-theorem volume report for a verified watertight 2-manifold triangle mesh.
#[derive(Debug, Clone, PartialEq)]
pub struct ClosedMeshVolumeReport {
    pub solid_id: String,
    pub vertex_count: usize,
    pub face_count: usize,
    pub watertight_manifold: bool,
    pub signed_volume_m3: Qty<Volume>,
    pub volume_m3: Qty<Volume>,
    pub surface_area_m2: Qty<AreaM2>,
    pub digest_hex: String,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Compute exact divergence-theorem volume `V = (1/6) sum v0 . (v1 x v2)` after proving
/// watertight directed-edge pairing (every half-edge `(a, b)` matches exactly one `(b, a)`).
pub fn evaluate_closed_mesh_volume(
    input: &ClosedMeshVolumeInput,
) -> Result<ClosedMeshVolumeReport, Refusal> {
    if input.solid_id.trim().is_empty() {
        return Err(domain_err("fmine-ops::asbuilt: solid_id must be non-empty"));
    }
    if input.vertices.len() < 4 || input.faces.len() < 4 {
        return Err(domain_err(
            "fmine-ops::asbuilt: closed 3D mesh requires at least 4 vertices and 4 faces",
        ));
    }
    for v in &input.vertices {
        if !v.x_m.value().is_finite() || !v.y_m.value().is_finite() || !v.z_m.value().is_finite() {
            return Err(domain_err("fmine-ops::asbuilt: mesh vertex must be finite"));
        }
    }

    // Verify watertight 2-manifold: each directed half-edge occurs once, and its twin occurs once.
    let mut half_edges: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let v_len = input.vertices.len();
    for f in &input.faces {
        if f.i0 >= v_len || f.i1 >= v_len || f.i2 >= v_len {
            return Err(domain_err("fmine-ops::asbuilt: face index out of bounds"));
        }
        if f.i0 == f.i1 || f.i1 == f.i2 || f.i2 == f.i0 {
            return Err(domain_err(
                "fmine-ops::asbuilt: degenerate face with repeated vertex",
            ));
        }
        for &(a, b) in &[(f.i0, f.i1), (f.i1, f.i2), (f.i2, f.i0)] {
            *half_edges.entry((a, b)).or_insert(0) += 1;
        }
    }
    for (&(a, b), &count) in &half_edges {
        if count != 1 || half_edges.get(&(b, a)).copied().unwrap_or(0) != 1 {
            return Err(domain_err(format!(
                "fmine-ops::asbuilt: mesh '{}' is not a watertight oriented 2-manifold at edge ({a}, {b})",
                input.solid_id
            )));
        }
    }

    // Translate origin to vertex 0 for numerical stability on large mine UTM coordinates!
    let o = input.vertices[0];
    let ox = o.x_m.value();
    let oy = o.y_m.value();
    let oz = o.z_m.value();
    let mut signed_six_v = 0.0_f64;
    let mut area = 0.0_f64;
    for f in &input.faces {
        let a = input.vertices[f.i0];
        let b = input.vertices[f.i1];
        let c = input.vertices[f.i2];
        let ax = a.x_m.value() - ox;
        let ay = a.y_m.value() - oy;
        let az = a.z_m.value() - oz;
        let bx = b.x_m.value() - ox;
        let by = b.y_m.value() - oy;
        let bz = b.z_m.value() - oz;
        let cx = c.x_m.value() - ox;
        let cy = c.y_m.value() - oy;
        let cz = c.z_m.value() - oz;

        // Signed 6*V contribution: a . (b x c)
        let cross_bc_x = by * cz - bz * cy;
        let cross_bc_y = bz * cx - bx * cz;
        let cross_bc_z = bx * cy - by * cx;
        signed_six_v += ax * cross_bc_x + ay * cross_bc_y + az * cross_bc_z;

        // Triangle surface area: 0.5 * ||(b - a) x (c - a)||
        let ux = bx - ax;
        let uy = by - ay;
        let uz = bz - az;
        let vx = cx - ax;
        let vy = cy - ay;
        let vz = cz - az;
        let nx = uy * vz - uz * vy;
        let ny = uz * vx - ux * vz;
        let nz = ux * vy - uy * vx;
        area += 0.5 * sqrt(nx * nx + ny * ny + nz * nz);
    }

    let signed_volume_m3 = signed_six_v / 6.0;
    if signed_volume_m3 <= 0.0 {
        return Err(domain_err(format!(
            "fmine-ops::asbuilt: mesh '{}' has non-positive signed volume ({signed_volume_m3:.6} m^3); verify outward winding",
            input.solid_id
        )));
    }

    let mut enc = Encoder::new_frame(*b"MESH", 1);
    enc.put_str(&input.solid_id);
    enc.put_u64(input.vertices.len() as u64);
    enc.put_u64(input.faces.len() as u64);
    enc.put_u64(signed_volume_m3.to_bits());
    enc.put_u64(area.to_bits());
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(ClosedMeshVolumeReport {
        solid_id: input.solid_id.clone(),
        vertex_count: input.vertices.len(),
        face_count: input.faces.len(),
        watertight_manifold: true,
        signed_volume_m3: Qty::new(signed_volume_m3),
        volume_m3: Qty::new(signed_volume_m3),
        surface_area_m2: Qty::new(area),
        digest_hex,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Explicit swell/bulking conversion input from loose surveyed volume to dry tonnes (§16.2).
#[derive(Debug, Clone, PartialEq)]
pub struct SwellBulkingInput {
    pub domain_id: String,
    pub loose_volume_lcm: Qty<LooseVolume>,
    pub loose_volume_sigma_lcm: Qty<LooseVolume>,
    /// In-situ dry bank density `rho_bank` (t/bcm).
    pub in_situ_dry_density_t_per_bcm: Qty<BankDensity>,
    pub density_sigma_t_per_bcm: Qty<BankDensity>,
    /// Swell/bulking factor `SF = LCM / BCM >= 1.0` (e.g. `1.30` for 30% blast swell).
    pub swell_factor_lcm_per_bcm: Qty<Neutral>,
    pub swell_factor_sigma: Qty<Neutral>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SwellBulkingReport {
    pub domain_id: String,
    pub bank_volume_bcm: Qty<BankVolume>,
    pub loose_dry_density_t_per_lcm: Qty<LooseDensity>,
    pub dry_tonnes_nominal: Qty<Mass, Dry>,
    /// First-order propagated 1-sigma uncertainty across volume, density, AND swell factor.
    pub dry_tonnes_sigma: Qty<Mass, Dry>,
    /// Naive error if swell factor were ignored (`LCM * rho_bank - dry_tonnes_nominal`).
    pub unswelled_overstatement_tonnes: Qty<Mass, Dry>,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Convert surveyed loose cubic metres to dry tonnes with explicit uncertain swell/bulking (§16.2).
pub fn evaluate_swell_bulking_tonnes(
    input: &SwellBulkingInput,
) -> Result<SwellBulkingReport, Refusal> {
    if input.domain_id.trim().is_empty() {
        return Err(domain_err(
            "fmine-ops::asbuilt: domain_id must be non-empty",
        ));
    }
    let loose_volume_lcm = input.loose_volume_lcm.value();
    let loose_volume_sigma_lcm = input.loose_volume_sigma_lcm.value();
    let in_situ_dry_density_t_per_bcm = input.in_situ_dry_density_t_per_bcm.value();
    let density_sigma_t_per_bcm = input.density_sigma_t_per_bcm.value();
    let swell_factor_lcm_per_bcm = input.swell_factor_lcm_per_bcm.value();
    let swell_factor_sigma = input.swell_factor_sigma.value();
    check_pos(loose_volume_lcm, "loose_volume_lcm")?;
    check_nonneg(loose_volume_sigma_lcm, "loose_volume_sigma_lcm")?;
    check_pos(
        in_situ_dry_density_t_per_bcm,
        "in_situ_dry_density_t_per_bcm",
    )?;
    check_nonneg(density_sigma_t_per_bcm, "density_sigma_t_per_bcm")?;
    if !swell_factor_lcm_per_bcm.is_finite() || swell_factor_lcm_per_bcm < 1.0 {
        return Err(domain_err(
            "fmine-ops::asbuilt: swell_factor_lcm_per_bcm must be finite and >= 1.0",
        ));
    }
    check_nonneg(swell_factor_sigma, "swell_factor_sigma")?;

    let bank_volume_bcm = loose_volume_lcm / swell_factor_lcm_per_bcm;
    let loose_dry_density_t_per_lcm = in_situ_dry_density_t_per_bcm / swell_factor_lcm_per_bcm;
    let dry_tonnes_nominal = bank_volume_bcm * in_situ_dry_density_t_per_bcm;

    let rel_v = loose_volume_sigma_lcm / loose_volume_lcm;
    let rel_d = density_sigma_t_per_bcm / in_situ_dry_density_t_per_bcm;
    let rel_s = swell_factor_sigma / swell_factor_lcm_per_bcm;
    let dry_tonnes_sigma = dry_tonnes_nominal * sqrt(rel_v * rel_v + rel_d * rel_d + rel_s * rel_s);
    let unswelled_overstatement_tonnes =
        loose_volume_lcm * in_situ_dry_density_t_per_bcm - dry_tonnes_nominal;

    Ok(SwellBulkingReport {
        domain_id: input.domain_id.clone(),
        bank_volume_bcm: Qty::new(bank_volume_bcm),
        loose_dry_density_t_per_lcm: Qty::new(loose_dry_density_t_per_lcm),
        dry_tonnes_nominal: Qty::new(dry_tonnes_nominal),
        dry_tonnes_sigma: Qty::new(dry_tonnes_sigma),
        unswelled_overstatement_tonnes: Qty::new(unswelled_overstatement_tonnes),
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}
