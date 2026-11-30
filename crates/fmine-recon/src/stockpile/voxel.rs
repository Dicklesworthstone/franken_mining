//! `StockpileVoxelTwin` on sparse `fmine_geom::vdb::VdbGrid<u32>` (3D parcel provenance,
//! angle-of-repose dumping, voxel-age sulfide oxidation kinetics, Cortez `E194` sonic-drill
//! conditioning, Pueblo Viejo `E666` plant coarse-ore cone latent balance) and 3D Heap-Leach
//! Lift/Cell Impulse-Response Percolation Convolution (`BD-312`, plan §20.8).
//! Determinism: BitwisePortable (canonical `VdbGrid` / `BTreeMap` iteration, `fmine_core::det`
//! transcendentals, closed-form Erlang-N CDF convolution, and BLAKE3 digests).

use std::collections::{BTreeMap, BTreeSet};

use fmine_core::codec::Encoder;
use fmine_core::det;
use fmine_core::hash::blake3_hash;
use fmine_geom::vdb::{VdbGrid, VdbStats};

use crate::error::ReconError;

use super::{
    GRAMS_PER_TROY_OZ, MetallurgicalStateRequest, StockpileMetallurgicalState,
    SulfurDegradationCard, evaluate_stockpile_metallurgical_state,
};

/// Maximum voxel count allowed in a single `StockpileVoxelTwin` instance.
pub const MAX_VOXELS: usize = 250_000;

/// Maximum time steps admitted in a single heap-leach percolation convolution.
pub const MAX_PERCOLATION_STEPS: usize = 20_000;

/// Maximum lift/cell entries in a single heap-leach percolation convolution.
pub const MAX_PERCOLATION_CELLS: usize = 4_096;

/// Configuration for a sparse 3D `StockpileVoxelTwin` (`BD-312`, plan §20.8).
#[derive(Clone, Debug, PartialEq)]
pub struct VoxelGridSpec {
    pub stockpile_id: String,
    /// Isotropic cubic voxel edge length in metres (plan §20.8 typical range: `2.5–5.0 m`).
    pub voxel_size_m: f64,
    /// Loose dumped dry bulk density in `t/m³` (`> 0`).
    pub bulk_density_t_per_m3: f64,
    /// Angle of repose in degrees (`15.0..=60.0`; governs talus spreading on dump).
    pub angle_of_repose_deg: f64,
}

impl VoxelGridSpec {
    /// Validate physical grid parameters.
    pub fn validate(&self) -> Result<(), ReconError> {
        if self.stockpile_id.trim().is_empty()
            || self.stockpile_id.trim() != self.stockpile_id
            || self.stockpile_id.len() > 128
            || self.stockpile_id.chars().any(char::is_control)
        {
            return Err(ReconError::invalid(
                "stockpile.voxel.stockpile_id",
                "stockpile_id must be a trimmed non-empty label of at most 128 non-control bytes",
            ));
        }
        if !(self.voxel_size_m.is_finite() && (0.5..=25.0).contains(&self.voxel_size_m)) {
            return Err(ReconError::invalid(
                "stockpile.voxel.voxel_size_m",
                format!(
                    "voxel_size_m ({}) must be in [0.5, 25.0]",
                    self.voxel_size_m
                ),
            ));
        }
        if !(self.bulk_density_t_per_m3.is_finite() && self.bulk_density_t_per_m3 > 0.0) {
            return Err(ReconError::invalid(
                "stockpile.voxel.bulk_density_t_per_m3",
                format!(
                    "bulk_density_t_per_m3 ({}) must be finite and > 0",
                    self.bulk_density_t_per_m3
                ),
            ));
        }
        if !(self.angle_of_repose_deg.is_finite()
            && (15.0..=60.0).contains(&self.angle_of_repose_deg))
        {
            return Err(ReconError::invalid(
                "stockpile.voxel.angle_of_repose_deg",
                format!(
                    "angle_of_repose_deg ({}) must be in [15.0, 60.0]",
                    self.angle_of_repose_deg
                ),
            ));
        }
        Ok(())
    }

    /// Maximum dry tonnes held by one fully packed cubic voxel.
    #[must_use]
    fn voxel_capacity_tonnes(&self) -> f64 {
        self.voxel_size_m * self.voxel_size_m * self.voxel_size_m * self.bulk_density_t_per_m3
    }
}

/// One FMS truck-dump parcel routed onto the 3D stockpile voxel twin (`E194`, §20.8).
#[derive(Clone, Debug, PartialEq)]
pub struct DumpParcel {
    pub parcel_id: String,
    /// Source grade-control polygon or majority block ID (`E194`).
    pub source_polygon_id: String,
    /// FMS dump coordinate `[east_m, north_m, base_z_m]`.
    pub dump_coord_m: [f64; 3],
    /// Dry ore mass placed by this dump (`> 0`).
    pub dry_tonnes: f64,
    /// Grade-control grade mean (e.g. `g/t Au`, `>= 0`).
    pub grade_mean: f64,
    /// Grade-control grade standard deviation (`>= 0`).
    pub grade_sd: f64,
    /// Initial reactive sulfide sulphur content `S²⁻` in weight percent `[0, 100]`.
    pub sulfide_s_pct: f64,
    /// Total sulphur content `S_tot` in weight percent `[0, 100]` (`>= sulfide_s_pct`).
    pub stot_pct: f64,
    /// Dump timestamp in days (`>= 0`).
    pub dumped_at_days: f64,
}

/// Kinetic parameters for per-voxel sulfide oxidation exposure `theta_ox(v, t)` (§20.8).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OxidationKineticsSpec {
    /// Base first-order sulfide oxidation rate `r_0` (`day^-1`, `>= 0`).
    pub base_rate_per_day: f64,
    /// Dimensionless temperature multiplier `f_T(T)` (`> 0`).
    pub temperature_factor: f64,
    /// Surface oxygen availability multiplier `f_O2` (`> 0`).
    pub oxygen_availability_factor: f64,
    /// E-folding burial-depth attenuation length in metres (`> 0`, surface oxidizes faster than core).
    pub surface_depth_decay_m: f64,
}

impl OxidationKineticsSpec {
    /// Validate positive finite kinetics parameters.
    pub fn validate(&self) -> Result<(), ReconError> {
        if !(self.base_rate_per_day.is_finite()
            && self.base_rate_per_day >= 0.0
            && self.temperature_factor.is_finite()
            && self.temperature_factor > 0.0
            && self.oxygen_availability_factor.is_finite()
            && self.oxygen_availability_factor > 0.0
            && self.surface_depth_decay_m.is_finite()
            && self.surface_depth_decay_m > 0.0)
        {
            return Err(ReconError::invalid(
                "stockpile.voxel.oxidation_kinetics",
                "oxidation kinetics require finite nonnegative base_rate and strictly positive factors/depth decay",
            ));
        }
        Ok(())
    }
}

/// Request to advance per-voxel sulfide oxidation integration to `target_days`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OxidationAdvanceRequest {
    pub target_days: f64,
    pub kinetics: OxidationKineticsSpec,
}

/// Cortez-style (`E194`) sonic-drill vertical intercept conditioning voxel grade & oxidation posteriors.
#[derive(Clone, Debug, PartialEq)]
pub struct SonicDrillIntercept {
    pub hole_id: String,
    pub collar_xy_m: [f64; 2],
    pub z_from_m: f64,
    pub z_to_m: f64,
    pub measured_grade: f64,
    pub assay_sd: f64,
    pub measured_theta_ox: Option<f64>,
    pub theta_ox_sd: Option<f64>,
}

/// Result of conditioning voxels along a sonic-drill intercept.
#[derive(Clone, Debug, PartialEq)]
pub struct SonicConditioningResult {
    pub hole_id: String,
    pub conditioned_voxels: usize,
    pub mean_grade_variance_reduction: f64,
}

/// Request to reconcile voxel dry tonnages to a volumetric survey without collapsing grade uncertainty.
#[derive(Clone, Debug, PartialEq)]
pub struct VolumetricSurveyUpdate {
    pub survey_id: String,
    pub surveyed_dry_tonnes: f64,
}

/// Result of reconciling active voxel dry tonnages to a volumetric survey (`E194`).
#[derive(Clone, Debug, PartialEq)]
pub struct VolumetricSurveyResult {
    pub survey_id: String,
    pub prior_tonnes: f64,
    pub surveyed_dry_tonnes: f64,
    pub scale_factor: f64,
    pub active_voxels: u64,
    pub digest_hex: String,
}

/// Request to extract a 3D loader reclaim cut `[min_m, max_m]` at `reclaim_at_days`.
#[derive(Clone, Debug, PartialEq)]
pub struct ReclaimCutSpec {
    pub cut_id: String,
    pub min_m: [f64; 3],
    pub max_m: [f64; 3],
    pub reclaim_at_days: f64,
    pub kinetics: Option<OxidationKineticsSpec>,
    pub recovery_card: Option<SulfurDegradationCard>,
    pub stot_pct_sd: f64,
    pub corg_pct_mean: f64,
}

/// Extracted parcel-mix, grade posterior, oxidation exposure, and degraded recovery for one reclaim cut.
#[derive(Clone, Debug, PartialEq)]
pub struct ReclaimCutResult {
    pub cut_id: String,
    pub reclaimed_voxels: usize,
    pub reclaimed_tonnes: f64,
    pub reclaimed_metal_t_gt: f64,
    pub reclaim_grade_mean: f64,
    pub reclaim_grade_sd: f64,
    pub mean_age_days: f64,
    pub mean_oxidation_exposure_theta: f64,
    pub max_oxidation_exposure_theta: f64,
    pub source_polygon_shares: BTreeMap<String, f64>,
    pub degraded_recovery: Option<StockpileMetallurgicalState>,
    pub remaining_active_voxels: u64,
    pub remaining_tonnes: f64,
    pub vdb_stats: VdbStats,
    pub digest_hex: String,
}

impl ReclaimCutResult {
    /// `INV-002`: stockpile voxel reconciliation never classifies reserves or authorizes execution.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }
}

/// Per-voxel state stored in dense slots addressed by active 1-based indices in `VdbGrid<u32>`.
#[derive(Clone, Debug, PartialEq)]
pub struct VoxelParcelState {
    pub coord: [i32; 3],
    pub dry_tonnes: f64,
    pub grade_mean: f64,
    pub grade_var: f64,
    pub sulfide_s_pct_initial: f64,
    pub sulfide_s_pct_remaining: f64,
    pub stot_pct: f64,
    pub dumped_at_days: f64,
    pub oxidation_exposure_theta: f64,
    pub theta_ox_var: f64,
    pub source_tonnes: BTreeMap<String, f64>,
    pub sonic_conditioned: bool,
}

/// Summary snapshot of the current 3D stockpile voxel twin.
#[derive(Clone, Debug, PartialEq)]
pub struct StockpileVoxelSummary {
    pub stockpile_id: String,
    pub current_days: f64,
    pub active_voxels: u64,
    pub total_tonnes: f64,
    pub total_metal_t_gt: f64,
    pub mean_grade: f64,
    pub grade_sd: f64,
    pub mean_oxidation_exposure_theta: f64,
    pub max_height_m: f64,
    pub vdb_stats: VdbStats,
    pub digest_hex: String,
}

/// 3D sparse voxel stockpile twin backed by `fmine_geom::vdb::VdbGrid<u32>` (`BD-312`, §20.8).
pub struct StockpileVoxelTwin {
    spec: VoxelGridSpec,
    grid: VdbGrid<u32>,
    slots: Vec<VoxelParcelState>,
    column_heights: BTreeMap<(i32, i32), i32>,
    current_days: f64,
}

impl StockpileVoxelTwin {
    /// Create an empty `StockpileVoxelTwin` on a fresh sparse `VdbGrid<u32>`.
    pub fn new(spec: VoxelGridSpec) -> Result<Self, ReconError> {
        spec.validate()?;
        Ok(Self {
            spec,
            grid: VdbGrid::new(0u32),
            slots: Vec::new(),
            column_heights: BTreeMap::new(),
            current_days: 0.0,
        })
    }

    /// Borrow the immutable grid specification.
    #[must_use]
    pub fn spec(&self) -> &VoxelGridSpec {
        &self.spec
    }

    /// Borrow the underlying sparse `VdbGrid<u32>` topology (active voxel -> 1-based slot index).
    #[must_use]
    pub fn vdb_grid(&self) -> &VdbGrid<u32> {
        &self.grid
    }

    /// Look up the active voxel state at integer grid coordinate `coord`.
    #[must_use]
    pub fn voxel_at(&self, coord: [i32; 3]) -> Option<&VoxelParcelState> {
        let idx = self.grid.get(coord);
        if idx == 0 {
            None
        } else {
            self.slots.get((idx - 1) as usize)
        }
    }

    /// Place an FMS truck dump parcel with deterministic angle-of-repose talus spreading (`§20.8`).
    /// Strictly conserves dry tonnes and contained metal across all activated/updated voxels.
    pub fn dump_parcel(&mut self, parcel: &DumpParcel) -> Result<usize, ReconError> {
        validate_dump_parcel(parcel)?;
        if parcel.dumped_at_days < self.current_days {
            return Err(ReconError::invalid(
                "stockpile.voxel.dumped_at_days",
                format!(
                    "dump timestamp {} precedes twin clock {}",
                    parcel.dumped_at_days, self.current_days
                ),
            ));
        }
        let ix0 = floor_div_index(parcel.dump_coord_m[0], self.spec.voxel_size_m)?;
        let iy0 = floor_div_index(parcel.dump_coord_m[1], self.spec.voxel_size_m)?;
        let cap = self.spec.voxel_capacity_tonnes();
        let tan_repose = tan_deg(self.spec.angle_of_repose_deg);
        let max_ortho_step = (tan_repose.floor() as i32).max(1);
        let max_diag_step = ((tan_repose * det::sqrt(2.0)).floor() as i32).max(1);

        let max_new_voxels = (parcel.dry_tonnes / cap).ceil() as usize + 2;
        if self.slots.len().saturating_add(max_new_voxels) > MAX_VOXELS {
            return Err(ReconError::invalid(
                "stockpile.voxel.capacity",
                format!(
                    "dump parcel '{}' would exceed maximum {MAX_VOXELS} allocated voxels",
                    parcel.parcel_id
                ),
            ));
        }

        let mut remaining = parcel.dry_tonnes;
        let mut touched: BTreeSet<[i32; 3]> = BTreeSet::new();
        let mut iters = 0usize;
        let max_iters = max_new_voxels.saturating_mul(4).max(64);

        while remaining > 0.0 {
            iters += 1;
            if iters > max_iters {
                return Err(ReconError::NumericalFailure {
                    detail: format!(
                        "dump parcel '{}' exceeded maximum placement iterations ({max_iters})",
                        parcel.parcel_id
                    ),
                });
            }
            // Find the deterministic landing column via steepest-descent angle-of-repose roll.
            let (mut cx, mut cy) = (ix0, iy0);
            for _ in 0..4_096 {
                let h_cur = self.column_top_z(cx, cy);
                let mut best: Option<(i32, i32, i32)> = None; // (height_drop, nx, ny)
                for (dx, dy, max_step) in [
                    (-1, 0, max_ortho_step),
                    (1, 0, max_ortho_step),
                    (0, -1, max_ortho_step),
                    (0, 1, max_ortho_step),
                    (-1, -1, max_diag_step),
                    (-1, 1, max_diag_step),
                    (1, -1, max_diag_step),
                    (1, 1, max_diag_step),
                ] {
                    let (Some(nx), Some(ny)) = (cx.checked_add(dx), cy.checked_add(dy)) else {
                        continue;
                    };
                    let h_nbr = self.column_top_z(nx, ny);
                    let drop = h_cur - h_nbr;
                    if drop > max_step {
                        match best {
                            None => best = Some((drop, nx, ny)),
                            Some((b_drop, bx, by))
                                if drop > b_drop || (drop == b_drop && (nx, ny) < (bx, by)) =>
                            {
                                best = Some((drop, nx, ny));
                            }
                            _ => {}
                        }
                    }
                }
                match best {
                    Some((_, nx, ny)) => {
                        cx = nx;
                        cy = ny;
                    }
                    None => break,
                }
            }

            // Place into the top partially filled voxel of column (cx, cy), or stack a new voxel above it.
            let target_z = self.next_fillable_z(cx, cy, cap);
            let coord = [cx, cy, target_z];
            let existing_idx = self.grid.get(coord);
            let free_cap = if existing_idx == 0 {
                cap
            } else {
                (cap - self.slots[(existing_idx - 1) as usize].dry_tonnes).max(0.0)
            };
            let place_t = if remaining <= free_cap + 1e-12 * cap {
                remaining
            } else {
                free_cap
            };

            self.deposit_into_voxel(coord, place_t, parcel)?;
            touched.insert(coord);
            let col_entry = self.column_heights.entry((cx, cy)).or_insert(-1);
            if target_z > *col_entry {
                *col_entry = target_z;
            }
            remaining = (remaining - place_t).max(0.0);
        }

        self.current_days = parcel.dumped_at_days;
        Ok(touched.len())
    }

    /// Integrate per-voxel sulfide oxidation exposure `theta_ox(v, t)` up to `req.target_days` (§20.8).
    pub fn advance_oxidation(&mut self, req: &OxidationAdvanceRequest) -> Result<(), ReconError> {
        req.kinetics.validate()?;
        if !req.target_days.is_finite() || req.target_days < self.current_days {
            return Err(ReconError::invalid(
                "stockpile.voxel.target_days",
                format!(
                    "target_days ({}) must be finite and >= current clock ({})",
                    req.target_days, self.current_days
                ),
            ));
        }
        let dt = req.target_days - self.current_days;
        if dt == 0.0 {
            return Ok(());
        }

        let active_coords: Vec<([i32; 3], u32)> = self.grid.iter_active().collect();
        for (coord, slot_idx) in active_coords {
            if slot_idx == 0 {
                continue;
            }
            let top_z = self.column_top_z(coord[0], coord[1]);
            let depth_layers = (top_z - coord[2]).max(0) as f64;
            let depth_m = (depth_layers + 0.5) * self.spec.voxel_size_m;
            let o2_eff = req.kinetics.oxygen_availability_factor
                * det::exp(-depth_m / req.kinetics.surface_depth_decay_m);
            let k_eff = req.kinetics.base_rate_per_day * req.kinetics.temperature_factor * o2_eff;

            let slot = &mut self.slots[(slot_idx - 1) as usize];
            let s_prev = slot.sulfide_s_pct_remaining;
            let s_next = s_prev * det::exp(-k_eff * dt);
            let delta_theta = (s_prev - s_next).max(0.0) / 100.0;
            slot.sulfide_s_pct_remaining = s_next;
            slot.oxidation_exposure_theta += delta_theta;
        }

        self.current_days = req.target_days;
        Ok(())
    }

    /// Condition voxels intersected by a vertical sonic-drill intercept (`E194`) via exact
    /// Gaussian conjugate updating without collapsing unconditioned voxels' variance.
    pub fn apply_sonic_drill_intercept(
        &mut self,
        intercept: &SonicDrillIntercept,
    ) -> Result<SonicConditioningResult, ReconError> {
        if intercept.hole_id.trim().is_empty()
            || !intercept.collar_xy_m[0].is_finite()
            || !intercept.collar_xy_m[1].is_finite()
            || !intercept.z_from_m.is_finite()
            || !intercept.z_to_m.is_finite()
            || intercept.z_from_m >= intercept.z_to_m
            || !intercept.measured_grade.is_finite()
            || intercept.measured_grade < 0.0
            || !intercept.assay_sd.is_finite()
            || intercept.assay_sd <= 0.0
        {
            return Err(ReconError::invalid(
                "stockpile.voxel.sonic_intercept",
                "invalid sonic-drill intercept coordinates, depth interval, grade, or assay_sd",
            ));
        }
        match (intercept.measured_theta_ox, intercept.theta_ox_sd) {
            (Some(ox), Some(ox_sd)) => {
                if !(ox.is_finite()
                    && (0.0..=1.0).contains(&ox)
                    && ox_sd.is_finite()
                    && ox_sd > 0.0)
                {
                    return Err(ReconError::invalid(
                        "stockpile.voxel.sonic_intercept",
                        "invalid measured_theta_ox or theta_ox_sd",
                    ));
                }
            }
            (None, None) => {}
            _ => {
                return Err(ReconError::invalid(
                    "stockpile.voxel.sonic_intercept",
                    "measured_theta_ox and theta_ox_sd must be either both present or both absent",
                ));
            }
        }

        let ix = floor_div_index(intercept.collar_xy_m[0], self.spec.voxel_size_m)?;
        let iy = floor_div_index(intercept.collar_xy_m[1], self.spec.voxel_size_m)?;
        let obs_var = intercept.assay_sd * intercept.assay_sd;

        let active_coords: Vec<([i32; 3], u32)> = self.grid.iter_active().collect();
        let mut conditioned_voxels = 0usize;
        let mut var_red_sum = 0.0_f64;

        for (coord, slot_idx) in active_coords {
            if slot_idx == 0 || coord[0] != ix || coord[1] != iy {
                continue;
            }
            let z_lo = f64::from(coord[2]) * self.spec.voxel_size_m;
            let z_hi = z_lo + self.spec.voxel_size_m;
            if z_hi <= intercept.z_from_m || z_lo >= intercept.z_to_m {
                continue;
            }

            let slot = &mut self.slots[(slot_idx - 1) as usize];
            let prior_var = slot.grade_var;
            if prior_var > 0.0 {
                let post_var = 1.0 / (1.0 / prior_var + 1.0 / obs_var);
                let post_mean =
                    post_var * (slot.grade_mean / prior_var + intercept.measured_grade / obs_var);
                var_red_sum += (1.0 - post_var / prior_var).clamp(0.0, 1.0);
                slot.grade_mean = post_mean.max(0.0);
                slot.grade_var = post_var;
            }
            if let (Some(ox), Some(ox_sd)) = (intercept.measured_theta_ox, intercept.theta_ox_sd) {
                let ox_obs_var = ox_sd * ox_sd;
                let ox_prior_var = slot.theta_ox_var.max(1e-6);
                let ox_post_var = 1.0 / (1.0 / ox_prior_var + 1.0 / ox_obs_var);
                let ox_post_mean =
                    ox_post_var * (slot.oxidation_exposure_theta / ox_prior_var + ox / ox_obs_var);
                slot.oxidation_exposure_theta = ox_post_mean.clamp(0.0, 1.0);
                slot.theta_ox_var = ox_post_var;
            }
            slot.sonic_conditioned = true;
            conditioned_voxels += 1;
        }

        let mean_grade_variance_reduction = if conditioned_voxels > 0 {
            var_red_sum / conditioned_voxels as f64
        } else {
            0.0
        };
        Ok(SonicConditioningResult {
            hole_id: intercept.hole_id.clone(),
            conditioned_voxels,
            mean_grade_variance_reduction,
        })
    }

    /// Reconcile active voxel tonnages proportionally to a volumetric survey (`E194`),
    /// resetting tonnage while strictly preserving every voxel's `grade_mean` and `grade_var`.
    pub fn apply_volumetric_survey_tonnes(
        &mut self,
        survey: &VolumetricSurveyUpdate,
    ) -> Result<VolumetricSurveyResult, ReconError> {
        if survey.survey_id.trim().is_empty()
            || !survey.surveyed_dry_tonnes.is_finite()
            || survey.surveyed_dry_tonnes <= 0.0
        {
            return Err(ReconError::invalid(
                "stockpile.voxel.survey",
                "volumetric survey requires a non-empty survey_id and strictly positive tonnes",
            ));
        }
        let active: Vec<u32> = self.grid.iter_active().map(|(_, idx)| idx).collect();
        let current_t: f64 = active
            .iter()
            .filter(|&&idx| idx > 0)
            .map(|&idx| self.slots[(idx - 1) as usize].dry_tonnes)
            .sum();
        if !(current_t.is_finite() && current_t > 0.0) {
            return Err(ReconError::invalid(
                "stockpile.voxel.survey",
                "cannot apply volumetric survey to an empty voxel twin",
            ));
        }
        let scale = survey.surveyed_dry_tonnes / current_t;
        if !(scale.is_finite() && scale > 0.0) {
            return Err(ReconError::NumericalFailure {
                detail: "volumetric survey scale factor is non-finite or non-positive".to_string(),
            });
        }
        for idx in active {
            if idx == 0 {
                continue;
            }
            let slot = &mut self.slots[(idx - 1) as usize];
            slot.dry_tonnes *= scale;
            for v in slot.source_tonnes.values_mut() {
                *v *= scale;
            }
        }
        let active_voxels = self.grid.active_count();
        let mut enc = Encoder::new_frame(*b"VSRV", 1);
        enc.put_str(&self.spec.stockpile_id);
        enc.put_str(&survey.survey_id);
        enc.put_u64(active_voxels);
        enc.put_u64(current_t.to_bits());
        enc.put_u64(survey.surveyed_dry_tonnes.to_bits());
        enc.put_u64(scale.to_bits());
        let digest_hex = blake3_hash(&enc.finish()).to_hex();

        Ok(VolumetricSurveyResult {
            survey_id: survey.survey_id.clone(),
            prior_tonnes: current_t,
            surveyed_dry_tonnes: survey.surveyed_dry_tonnes,
            scale_factor: scale,
            active_voxels,
            digest_hex,
        })
    }

    /// Extract a 3D reclaim cut `[min_m, max_m]`, deactivating removed voxels in `VdbGrid`,
    /// propagating exact parcel-mix grade posterior `(mean, sd)`, age, oxidation exposure,
    /// source-polygon shares, and optional `SulfurDegradationCard` degraded recovery (`§20.8`).
    /// Atomic on error: validates kinetics, cut intersection, and recovery card before mutating state.
    pub fn reclaim_cut(&mut self, cut: &ReclaimCutSpec) -> Result<ReclaimCutResult, ReconError> {
        if cut.cut_id.trim().is_empty()
            || !cut.reclaim_at_days.is_finite()
            || cut.reclaim_at_days < self.current_days
        {
            return Err(ReconError::invalid(
                "stockpile.voxel.reclaim_cut",
                "reclaim cut requires non-empty cut_id and reclaim_at_days >= twin clock",
            ));
        }
        for axis in 0..3 {
            if !(cut.min_m[axis].is_finite()
                && cut.max_m[axis].is_finite()
                && cut.min_m[axis] < cut.max_m[axis])
            {
                return Err(ReconError::invalid(
                    "stockpile.voxel.reclaim_cut",
                    format!("invalid reclaim bounding box on axis {axis}"),
                ));
            }
        }
        if let Some(kinetics) = cut.kinetics {
            kinetics.validate()?;
        }

        let active: Vec<([i32; 3], u32)> = self.grid.iter_active().collect();
        let mut selected: Vec<([i32; 3], u32)> = Vec::new();
        for (coord, idx) in active {
            if idx == 0 {
                continue;
            }
            let cx = (f64::from(coord[0]) + 0.5) * self.spec.voxel_size_m;
            let cy = (f64::from(coord[1]) + 0.5) * self.spec.voxel_size_m;
            let cz = (f64::from(coord[2]) + 0.5) * self.spec.voxel_size_m;
            if cx >= cut.min_m[0]
                && cx <= cut.max_m[0]
                && cy >= cut.min_m[1]
                && cy <= cut.max_m[1]
                && cz >= cut.min_m[2]
                && cz <= cut.max_m[2]
            {
                selected.push((coord, idx));
            }
        }
        if selected.is_empty() {
            return Err(ReconError::invalid(
                "stockpile.voxel.reclaim_cut",
                format!(
                    "reclaim cut '{}' intersected zero active voxels",
                    cut.cut_id
                ),
            ));
        }

        // Compute post-oxidation exposure preview on selected voxels before mutating state so any
        // SulfurDegradationCard validation refusal leaves the voxel twin untouched.
        let dt = cut.reclaim_at_days - self.current_days;
        let mut total_t = 0.0_f64;
        let mut total_metal = 0.0_f64;
        let mut age_num = 0.0_f64;
        let mut ox_num = 0.0_f64;
        let mut max_ox = 0.0_f64;
        let mut stot_num = 0.0_f64;
        let mut sulf_init_num = 0.0_f64;
        let mut source_totals: BTreeMap<String, f64> = BTreeMap::new();

        for &(coord, idx) in &selected {
            let slot = &self.slots[(idx - 1) as usize];
            let projected_ox = if let Some(kinetics) = cut.kinetics
                && dt > 0.0
            {
                let top_z = self.column_top_z(coord[0], coord[1]);
                let depth_layers = (top_z - coord[2]).max(0) as f64;
                let depth_m = (depth_layers + 0.5) * self.spec.voxel_size_m;
                let o2_eff = kinetics.oxygen_availability_factor
                    * det::exp(-depth_m / kinetics.surface_depth_decay_m);
                let k_eff = kinetics.base_rate_per_day * kinetics.temperature_factor * o2_eff;
                let s_prev = slot.sulfide_s_pct_remaining;
                let s_next = s_prev * det::exp(-k_eff * dt);
                slot.oxidation_exposure_theta + (s_prev - s_next).max(0.0) / 100.0
            } else {
                slot.oxidation_exposure_theta
            };
            total_t += slot.dry_tonnes;
            total_metal += slot.dry_tonnes * slot.grade_mean;
            age_num += slot.dry_tonnes * (cut.reclaim_at_days - slot.dumped_at_days).max(0.0);
            ox_num += slot.dry_tonnes * projected_ox;
            if projected_ox > max_ox {
                max_ox = projected_ox;
            }
            stot_num += slot.dry_tonnes * slot.stot_pct;
            sulf_init_num += slot.dry_tonnes * slot.sulfide_s_pct_initial;
            for (poly, &mt) in &slot.source_tonnes {
                *source_totals.entry(poly.clone()).or_insert(0.0) += mt;
            }
        }

        // Exact independent voxel grade variance propagation: Var(sum w_i g_i) = sum w_i^2 var_i.
        let mut grade_var_sum = 0.0_f64;
        for &(_, idx) in &selected {
            let slot = &self.slots[(idx - 1) as usize];
            let w = slot.dry_tonnes / total_t;
            grade_var_sum += w * w * slot.grade_var;
        }
        let reclaim_grade_mean = total_metal / total_t;
        let reclaim_grade_sd = det::sqrt(grade_var_sum.max(0.0));
        let mean_age_days = age_num / total_t;
        let mean_ox = ox_num / total_t;
        let source_polygon_shares: BTreeMap<String, f64> = source_totals
            .into_iter()
            .map(|(k, v)| (k, v / total_t))
            .collect();

        let degraded_recovery = if let Some(card) = &cut.recovery_card {
            let stot_mean = stot_num / total_t;
            let sulf_init_mean = sulf_init_num / total_t;
            let (sulf_arg, days_arg, effective_rate) = if mean_ox > 0.0 {
                let s_arg = if sulf_init_mean > 0.0 {
                    sulf_init_mean
                } else {
                    100.0
                };
                let d_arg = if mean_age_days > 0.0 {
                    mean_age_days
                } else {
                    1.0
                };
                (s_arg, d_arg, (mean_ox * 100.0) / (s_arg * d_arg))
            } else {
                (sulf_init_mean, mean_age_days, 0.0)
            };
            Some(evaluate_stockpile_metallurgical_state(
                &MetallurgicalStateRequest {
                    stockpile_id: format!("{}:{}", self.spec.stockpile_id, cut.cut_id),
                    stot_pct_mean: stot_mean,
                    stot_pct_sd: cut.stot_pct_sd,
                    sulfide_s_pct_mean: sulf_arg,
                    corg_pct_mean: cut.corg_pct_mean,
                    exposure_days: days_arg,
                    oxidation_rate_per_day: effective_rate,
                    card: card.clone(),
                },
            )?)
        } else {
            None
        };

        // All validations and recovery card evaluations succeeded: commit state mutations atomically.
        if let Some(kinetics) = cut.kinetics {
            self.advance_oxidation(&OxidationAdvanceRequest {
                target_days: cut.reclaim_at_days,
                kinetics,
            })?;
        } else {
            self.current_days = cut.reclaim_at_days;
        }
        let mut touched_columns: BTreeSet<(i32, i32)> = BTreeSet::new();
        for &(coord, _) in &selected {
            self.grid.deactivate(coord);
            touched_columns.insert((coord[0], coord[1]));
        }
        self.refresh_column_heights(&touched_columns);

        let remaining_tonnes: f64 = self
            .grid
            .iter_active()
            .filter(|&(_, idx)| idx > 0)
            .map(|(_, idx)| self.slots[(idx - 1) as usize].dry_tonnes)
            .sum();
        let remaining_active_voxels = self.grid.active_count();
        let vdb_stats = self.grid.memory_stats();

        let mut enc = Encoder::new_frame(*b"VREC", 1);
        enc.put_str(&self.spec.stockpile_id);
        enc.put_str(&cut.cut_id);
        enc.put_u64(selected.len() as u64);
        enc.put_u64(total_t.to_bits());
        enc.put_u64(reclaim_grade_mean.to_bits());
        enc.put_u64(reclaim_grade_sd.to_bits());
        enc.put_u64(mean_ox.to_bits());
        enc.put_u64(source_polygon_shares.len() as u64);
        for (poly, share) in &source_polygon_shares {
            enc.put_str(poly);
            enc.put_u64(share.to_bits());
        }
        enc.put_u64(remaining_active_voxels);
        let digest_hex = blake3_hash(&enc.finish()).to_hex();

        Ok(ReclaimCutResult {
            cut_id: cut.cut_id.clone(),
            reclaimed_voxels: selected.len(),
            reclaimed_tonnes: total_t,
            reclaimed_metal_t_gt: total_metal,
            reclaim_grade_mean,
            reclaim_grade_sd,
            mean_age_days,
            mean_oxidation_exposure_theta: mean_ox,
            max_oxidation_exposure_theta: max_ox,
            source_polygon_shares,
            degraded_recovery,
            remaining_active_voxels,
            remaining_tonnes,
            vdb_stats,
            digest_hex,
        })
    }

    /// Snapshot summary of all active voxels in the twin.
    #[must_use]
    pub fn summary(&self) -> StockpileVoxelSummary {
        let mut total_t = 0.0_f64;
        let mut total_metal = 0.0_f64;
        let mut ox_num = 0.0_f64;
        let mut max_z: i32 = -1;
        let active: Vec<([i32; 3], u32)> = self.grid.iter_active().collect();
        for &(coord, idx) in &active {
            if idx == 0 {
                continue;
            }
            let slot = &self.slots[(idx - 1) as usize];
            total_t += slot.dry_tonnes;
            total_metal += slot.dry_tonnes * slot.grade_mean;
            ox_num += slot.dry_tonnes * slot.oxidation_exposure_theta;
            if coord[2] > max_z {
                max_z = coord[2];
            }
        }
        let (mean_grade, grade_sd, mean_ox) = if total_t > 0.0 {
            let mut gv = 0.0_f64;
            for &(_, idx) in &active {
                if idx == 0 {
                    continue;
                }
                let slot = &self.slots[(idx - 1) as usize];
                let w = slot.dry_tonnes / total_t;
                gv += w * w * slot.grade_var;
            }
            (
                total_metal / total_t,
                det::sqrt(gv.max(0.0)),
                ox_num / total_t,
            )
        } else {
            (0.0, 0.0, 0.0)
        };
        let max_height_m = if max_z >= 0 {
            f64::from(max_z + 1) * self.spec.voxel_size_m
        } else {
            0.0
        };
        let vdb_stats = self.grid.memory_stats();
        let active_voxels = self.grid.active_count();

        let mut enc = Encoder::new_frame(*b"VSUM", 1);
        enc.put_str(&self.spec.stockpile_id);
        enc.put_u64(self.current_days.to_bits());
        enc.put_u64(active_voxels);
        enc.put_u64(total_t.to_bits());
        enc.put_u64(mean_grade.to_bits());
        enc.put_u64(grade_sd.to_bits());
        enc.put_u64(mean_ox.to_bits());
        let digest_hex = blake3_hash(&enc.finish()).to_hex();

        StockpileVoxelSummary {
            stockpile_id: self.spec.stockpile_id.clone(),
            current_days: self.current_days,
            active_voxels,
            total_tonnes: total_t,
            total_metal_t_gt: total_metal,
            mean_grade,
            grade_sd,
            mean_oxidation_exposure_theta: mean_ox,
            max_height_m,
            vdb_stats,
            digest_hex,
        }
    }

    fn column_top_z(&self, x: i32, y: i32) -> i32 {
        self.column_heights.get(&(x, y)).copied().unwrap_or(-1)
    }

    fn next_fillable_z(&self, x: i32, y: i32, cap: f64) -> i32 {
        let top_z = self.column_top_z(x, y);
        if top_z < 0 {
            return 0;
        }
        let idx = self.grid.get([x, y, top_z]);
        if idx > 0 && self.slots[(idx - 1) as usize].dry_tonnes + 1e-9 * cap < cap {
            top_z
        } else {
            top_z + 1
        }
    }

    fn deposit_into_voxel(
        &mut self,
        coord: [i32; 3],
        mass_t: f64,
        parcel: &DumpParcel,
    ) -> Result<(), ReconError> {
        let existing_idx = self.grid.get(coord);
        if existing_idx == 0 {
            if self.slots.len() >= MAX_VOXELS {
                return Err(ReconError::invalid(
                    "stockpile.voxel.capacity",
                    format!("voxel twin exceeded maximum {MAX_VOXELS} allocated voxels"),
                ));
            }
            let mut source_tonnes = BTreeMap::new();
            source_tonnes.insert(parcel.source_polygon_id.clone(), mass_t);
            self.slots.push(VoxelParcelState {
                coord,
                dry_tonnes: mass_t,
                grade_mean: parcel.grade_mean,
                grade_var: parcel.grade_sd * parcel.grade_sd,
                sulfide_s_pct_initial: parcel.sulfide_s_pct,
                sulfide_s_pct_remaining: parcel.sulfide_s_pct,
                stot_pct: parcel.stot_pct,
                dumped_at_days: parcel.dumped_at_days,
                oxidation_exposure_theta: 0.0,
                theta_ox_var: 1e-4,
                source_tonnes,
                sonic_conditioned: false,
            });
            let slot_id = self.slots.len() as u32;
            self.grid.set(coord, slot_id);
        } else {
            let slot = &mut self.slots[(existing_idx - 1) as usize];
            let old_t = slot.dry_tonnes;
            let new_t = old_t + mass_t;
            let w_old = old_t / new_t;
            let w_new = mass_t / new_t;
            slot.grade_mean = w_old * slot.grade_mean + w_new * parcel.grade_mean;
            slot.grade_var = w_old * w_old * slot.grade_var
                + w_new * w_new * (parcel.grade_sd * parcel.grade_sd);
            slot.sulfide_s_pct_initial =
                w_old * slot.sulfide_s_pct_initial + w_new * parcel.sulfide_s_pct;
            slot.sulfide_s_pct_remaining =
                w_old * slot.sulfide_s_pct_remaining + w_new * parcel.sulfide_s_pct;
            slot.stot_pct = w_old * slot.stot_pct + w_new * parcel.stot_pct;
            slot.dumped_at_days = w_old * slot.dumped_at_days + w_new * parcel.dumped_at_days;
            slot.oxidation_exposure_theta *= w_old;
            slot.dry_tonnes = new_t;
            *slot
                .source_tonnes
                .entry(parcel.source_polygon_id.clone())
                .or_insert(0.0) += mass_t;
        }
        Ok(())
    }

    fn refresh_column_heights(&mut self, cols: &BTreeSet<(i32, i32)>) {
        let mut new_max: BTreeMap<(i32, i32), i32> = BTreeMap::new();
        for (coord, _) in self.grid.iter_active() {
            let key = (coord[0], coord[1]);
            if cols.contains(&key) {
                let entry = new_max.entry(key).or_insert(-1);
                if coord[2] > *entry {
                    *entry = coord[2];
                }
            }
        }
        for &col in cols {
            match new_max.get(&col) {
                Some(&h) if h >= 0 => {
                    self.column_heights.insert(col, h);
                }
                _ => {
                    self.column_heights.remove(&col);
                }
            }
        }
    }
}

/// One monthly period of a plant coarse-ore surge cone latent balance (Pueblo Viejo `E666`, §20.8).
#[derive(Clone, Debug, PartialEq)]
pub struct PlantConeMonthInput {
    pub period_id: String,
    pub crusher_in_kt: f64,
    pub crusher_in_grade_g_per_t: f64,
    pub mill_out_kt: f64,
    pub mill_out_grade_g_per_t: f64,
}

/// Multi-month plant coarse-ore cone balance request carrying opening cone state explicitly (`E666`).
#[derive(Clone, Debug, PartialEq)]
pub struct PlantConeScheduleRequest {
    pub site_id: String,
    pub opening_cone_kt: f64,
    pub opening_cone_grade_g_per_t: f64,
    pub months: Vec<PlantConeMonthInput>,
}

/// Per-month rolled-forward cone inventory state (`kt`, `koz`, implied grade `g/t`).
#[derive(Clone, Debug, PartialEq)]
pub struct PlantConeMonthState {
    pub period_id: String,
    pub opening_kt: f64,
    pub opening_koz: f64,
    pub closing_kt: f64,
    pub closing_koz: f64,
    pub closing_grade_g_per_t: f64,
    pub delta_kt: f64,
    pub delta_koz: f64,
}

/// Complete rolled-forward plant coarse-ore cone latent balance (`BD-312`, `E666`).
#[derive(Clone, Debug, PartialEq)]
pub struct PlantConeScheduleResult {
    pub site_id: String,
    pub months: Vec<PlantConeMonthState>,
    pub total_delta_kt: f64,
    pub total_delta_koz: f64,
    pub final_cone_kt: f64,
    pub final_cone_grade_g_per_t: f64,
    pub digest_hex: String,
}

/// Roll a plant coarse-ore surge cone forward across monthly balances without plugs (`BD-312`, `E666`).
/// Refuses any negative closing cone tonnage or metal (`FMINE-REF-109`).
pub fn simulate_plant_cone_balance(
    req: &PlantConeScheduleRequest,
) -> Result<PlantConeScheduleResult, ReconError> {
    if req.site_id.trim().is_empty()
        || req.months.is_empty()
        || !(req.opening_cone_kt.is_finite()
            && req.opening_cone_kt >= 0.0
            && req.opening_cone_grade_g_per_t.is_finite()
            && req.opening_cone_grade_g_per_t >= 0.0)
    {
        return Err(ReconError::invalid(
            "stockpile.cone",
            "invalid site_id, empty months, or negative opening cone state",
        ));
    }
    let mut cur_kt = req.opening_cone_kt;
    let mut cur_koz = req.opening_cone_kt * req.opening_cone_grade_g_per_t / GRAMS_PER_TROY_OZ;
    let open_koz_initial = cur_koz;
    let mut states = Vec::with_capacity(req.months.len());

    for m in &req.months {
        if m.period_id.trim().is_empty()
            || !(m.crusher_in_kt.is_finite()
                && m.crusher_in_kt >= 0.0
                && m.crusher_in_grade_g_per_t.is_finite()
                && m.crusher_in_grade_g_per_t >= 0.0
                && m.mill_out_kt.is_finite()
                && m.mill_out_kt >= 0.0
                && m.mill_out_grade_g_per_t.is_finite()
                && m.mill_out_grade_g_per_t >= 0.0)
        {
            return Err(ReconError::invalid(
                "stockpile.cone.month",
                format!("invalid flow inputs for period '{}'", m.period_id),
            ));
        }
        let in_koz = m.crusher_in_kt * m.crusher_in_grade_g_per_t / GRAMS_PER_TROY_OZ;
        let out_koz = m.mill_out_kt * m.mill_out_grade_g_per_t / GRAMS_PER_TROY_OZ;
        let next_kt = cur_kt + m.crusher_in_kt - m.mill_out_kt;
        let next_koz = cur_koz + in_koz - out_koz;
        if !(next_kt.is_finite() && next_koz.is_finite()) || next_kt < -1e-9 || next_koz < -1e-9 {
            return Err(ReconError::invalid(
                "stockpile.cone.conservation",
                format!(
                    "period '{}' drives plant cone negative (kt={next_kt:.4}, koz={next_koz:.4})",
                    m.period_id
                ),
            ));
        }
        let next_kt = next_kt.max(0.0);
        let next_koz = next_koz.max(0.0);
        let closing_grade = if next_kt > 0.0 {
            next_koz * GRAMS_PER_TROY_OZ / next_kt
        } else {
            0.0
        };
        states.push(PlantConeMonthState {
            period_id: m.period_id.clone(),
            opening_kt: cur_kt,
            opening_koz: cur_koz,
            closing_kt: next_kt,
            closing_koz: next_koz,
            closing_grade_g_per_t: closing_grade,
            delta_kt: next_kt - cur_kt,
            delta_koz: next_koz - cur_koz,
        });
        cur_kt = next_kt;
        cur_koz = next_koz;
    }

    let final_grade = if cur_kt > 0.0 {
        cur_koz * GRAMS_PER_TROY_OZ / cur_kt
    } else {
        0.0
    };
    let mut enc = Encoder::new_frame(*b"CONE", 1);
    enc.put_str(&req.site_id);
    enc.put_u64(states.len() as u64);
    for st in &states {
        enc.put_str(&st.period_id);
        enc.put_u64(st.closing_kt.to_bits());
        enc.put_u64(st.closing_koz.to_bits());
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(PlantConeScheduleResult {
        site_id: req.site_id.clone(),
        months: states,
        total_delta_kt: cur_kt - req.opening_cone_kt,
        total_delta_koz: cur_koz - open_koz_initial,
        final_cone_kt: cur_kt,
        final_cone_grade_g_per_t: final_grade,
        digest_hex,
    })
}

/// One 3D heap-leach lift/cell contributing to pregnant leach solution (PLS) percolation (§20.8).
#[derive(Clone, Debug, PartialEq)]
pub struct HeapLiftCellSpec {
    pub cell_id: String,
    /// 1-based vertical lift index (higher lifts percolate through deeper path).
    pub lift_index: u32,
    pub cell_xy: [i32; 2],
    /// Placed contained metal `M_{l,c}` in troy oz (`> 0`).
    pub placed_metal_oz: f64,
    /// Ultimate leachable recovery fraction `R_inf` in `(0, 1]`.
    pub ultimate_recovery: f64,
    /// Irrigation start day `t_{0,l,c}` (`>= 0`).
    pub irrigation_start_day: f64,
    /// Instantaneous bypass channeling fraction `alpha` in `[0, 1)`.
    pub bypass_fraction: f64,
    /// Dead-volume fraction `beta` in `[0, 1)` (effective residence time `tau_bar = (1 - beta) * tau_0`).
    pub dead_volume_fraction: f64,
    /// Number of CSTR percolation tanks in series `N` in `1..=32`.
    pub n_tanks: u32,
    /// Nominal residence time `tau_0 = V / Q_nom` in days (`> 0`).
    pub nominal_residence_days: f64,
}

/// Request to run 3D heap-leach lift/cell impulse-response percolation convolution (`BD-312`, §20.8).
#[derive(Clone, Debug, PartialEq)]
pub struct HeapPercolationRequest {
    pub pad_id: String,
    pub cells: Vec<HeapLiftCellSpec>,
    pub time_step_days: f64,
    pub horizon_days: f64,
    /// Optional per-step relative irrigation flow `q_k = Q(t_k) / Q_nom >= 0`; when provided,
    /// convolution runs in exact throughput-volume coordinates `theta(t) = integral q(tau) dtau`.
    pub irrigation_flow_schedule: Option<Vec<f64>>,
}

/// Time-series PLS metal rate and exact recoverable-metal conservation over the pad (`BD-312`).
#[derive(Clone, Debug, PartialEq)]
pub struct HeapPercolationResult {
    pub pad_id: String,
    pub time_days: Vec<f64>,
    pub throughput_volume_days: Vec<f64>,
    pub pls_metal_rate_oz_per_day: Vec<f64>,
    pub cumulative_leached_oz: Vec<f64>,
    pub remaining_recoverable_oz: Vec<f64>,
    pub total_recoverable_oz: f64,
    pub final_leached_oz: f64,
    pub final_remaining_oz: f64,
    pub conservation_residual_oz: f64,
    pub digest_hex: String,
}

/// Exact Erlang-N CDF `F_N(x) = 1 - exp(-lambda * x) * sum_{k=0}^{N-1} (lambda * x)^k / k!`.
fn erlang_cdf(n_tanks: u32, rate_lambda: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let lx = rate_lambda * x;
    if lx > 700.0 {
        return 1.0;
    }
    let mut term = 1.0_f64;
    let mut sum = 1.0_f64;
    for k in 1..n_tanks {
        term *= lx / f64::from(k);
        sum += term;
    }
    (1.0 - det::exp(-lx) * sum).clamp(0.0, 1.0)
}

/// Convolve 3D lift/cell placements with exact Erlang-N + bypass/dead-volume percolation kernels
/// in clock time or variable-flow throughput-volume coordinates (`BD-312`, plan §20.8, line 8734).
pub fn convolve_heap_percolation(
    req: &HeapPercolationRequest,
) -> Result<HeapPercolationResult, ReconError> {
    if req.pad_id.trim().is_empty()
        || req.cells.is_empty()
        || req.cells.len() > MAX_PERCOLATION_CELLS
        || !(req.time_step_days.is_finite()
            && req.time_step_days > 0.0
            && req.horizon_days.is_finite()
            && req.horizon_days >= req.time_step_days)
    {
        return Err(ReconError::invalid(
            "stockpile.heap.percolation",
            "invalid pad_id, cell count, time_step_days, or horizon_days",
        ));
    }

    let n_steps_f = (req.horizon_days / req.time_step_days).ceil();
    if !(n_steps_f.is_finite() && n_steps_f >= 1.0 && n_steps_f <= MAX_PERCOLATION_STEPS as f64) {
        return Err(ReconError::invalid(
            "stockpile.heap.percolation",
            format!("step count ({n_steps_f}) outside 1..={MAX_PERCOLATION_STEPS}"),
        ));
    }
    let n_steps = n_steps_f as usize;

    let flows: Vec<f64> = match &req.irrigation_flow_schedule {
        None => vec![1.0; n_steps],
        Some(sched) => {
            if sched.len() != n_steps || sched.iter().any(|&q| !q.is_finite() || q < 0.0) {
                return Err(ReconError::invalid(
                    "stockpile.heap.flow_schedule",
                    format!(
                        "irrigation_flow_schedule must have length {n_steps} with finite nonnegative flows"
                    ),
                ));
            }
            sched.clone()
        }
    };

    let mut seen_cells = BTreeSet::new();
    let mut total_recoverable_oz = 0.0_f64;
    for cell in &req.cells {
        if cell.cell_id.trim().is_empty() || !seen_cells.insert(cell.cell_id.as_str()) {
            return Err(ReconError::invalid(
                "stockpile.heap.cell",
                format!("empty or duplicate cell_id '{}'", cell.cell_id),
            ));
        }
        if cell.lift_index == 0
            || cell.n_tanks == 0
            || cell.n_tanks > 32
            || !(cell.placed_metal_oz.is_finite()
                && cell.placed_metal_oz > 0.0
                && cell.ultimate_recovery.is_finite()
                && cell.ultimate_recovery > 0.0
                && cell.ultimate_recovery <= 1.0
                && cell.irrigation_start_day.is_finite()
                && cell.irrigation_start_day >= 0.0
                && cell.bypass_fraction.is_finite()
                && (0.0..1.0).contains(&cell.bypass_fraction)
                && cell.dead_volume_fraction.is_finite()
                && (0.0..1.0).contains(&cell.dead_volume_fraction)
                && cell.nominal_residence_days.is_finite()
                && cell.nominal_residence_days > 0.0)
        {
            return Err(ReconError::invalid(
                "stockpile.heap.cell",
                format!(
                    "invalid physical parameters on heap cell '{}'",
                    cell.cell_id
                ),
            ));
        }
        total_recoverable_oz += cell.placed_metal_oz * cell.ultimate_recovery;
    }

    // Build cumulative throughput-volume time theta[k] at step boundaries k = 0..=n_steps.
    let mut theta_edges = Vec::with_capacity(n_steps + 1);
    theta_edges.push(0.0_f64);
    for &q in &flows {
        let prev = theta_edges.last().copied().unwrap_or(0.0);
        theta_edges.push(prev + q * req.time_step_days);
    }

    let mut step_leached = vec![0.0_f64; n_steps];
    let mut total_final_remaining = 0.0_f64;

    for cell in &req.cells {
        let rec_oz = cell.placed_metal_oz * cell.ultimate_recovery;
        let tau_bar = (1.0 - cell.dead_volume_fraction) * cell.nominal_residence_days;
        let rate_lambda = f64::from(cell.n_tanks) / tau_bar;

        // Interpolate throughput-volume coordinate theta_0 at irrigation_start_day.
        let t0 = cell.irrigation_start_day;
        let start_step = (t0 / req.time_step_days).floor() as usize;
        if start_step >= n_steps {
            total_final_remaining += rec_oz;
            continue;
        }
        let frac =
            ((t0 - (start_step as f64) * req.time_step_days) / req.time_step_days).clamp(0.0, 1.0);
        let theta_0 = theta_edges[start_step]
            + frac * (theta_edges[start_step + 1] - theta_edges[start_step]);

        let mut cell_leached = 0.0_f64;
        let mut bypass_pending = cell.bypass_fraction > 0.0;
        for (k, out) in step_leached.iter_mut().enumerate().skip(start_step) {
            let x_lo = (theta_edges[k] - theta_0).max(0.0);
            let x_hi = (theta_edges[k + 1] - theta_0).max(0.0);
            let bypass_part = if bypass_pending && x_hi > x_lo {
                bypass_pending = false;
                cell.bypass_fraction
            } else {
                0.0
            };
            let matrix_part = (1.0 - cell.bypass_fraction)
                * (erlang_cdf(cell.n_tanks, rate_lambda, x_hi)
                    - erlang_cdf(cell.n_tanks, rate_lambda, x_lo))
                .max(0.0);
            let dm = rec_oz * (bypass_part + matrix_part);
            *out += dm;
            cell_leached += dm;
        }
        total_final_remaining += (rec_oz - cell_leached).max(0.0);
    }

    let mut time_days = Vec::with_capacity(n_steps);
    let mut throughput_volume_days = Vec::with_capacity(n_steps);
    let mut pls_metal_rate_oz_per_day = Vec::with_capacity(n_steps);
    let mut cumulative_leached_oz = Vec::with_capacity(n_steps);
    let mut remaining_recoverable_oz = Vec::with_capacity(n_steps);
    let mut cum = 0.0_f64;
    for (k, &dm) in step_leached.iter().enumerate() {
        cum += dm;
        time_days.push(((k + 1) as f64) * req.time_step_days);
        throughput_volume_days.push(theta_edges[k + 1]);
        pls_metal_rate_oz_per_day.push(dm / req.time_step_days);
        cumulative_leached_oz.push(cum);
        remaining_recoverable_oz.push((total_recoverable_oz - cum).max(0.0));
    }

    let conservation_residual_oz = (cum + total_final_remaining - total_recoverable_oz).abs();
    let mut enc = Encoder::new_frame(*b"HPRC", 1);
    enc.put_str(&req.pad_id);
    enc.put_u64(req.cells.len() as u64);
    enc.put_u64(n_steps as u64);
    enc.put_u64(total_recoverable_oz.to_bits());
    enc.put_u64(cum.to_bits());
    enc.put_u64(total_final_remaining.to_bits());
    for &rate in &pls_metal_rate_oz_per_day {
        enc.put_u64(rate.to_bits());
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(HeapPercolationResult {
        pad_id: req.pad_id.clone(),
        time_days,
        throughput_volume_days,
        pls_metal_rate_oz_per_day,
        cumulative_leached_oz,
        remaining_recoverable_oz,
        total_recoverable_oz,
        final_leached_oz: cum,
        final_remaining_oz: total_final_remaining,
        conservation_residual_oz,
        digest_hex,
    })
}

fn validate_dump_parcel(parcel: &DumpParcel) -> Result<(), ReconError> {
    if parcel.parcel_id.trim().is_empty() || parcel.source_polygon_id.trim().is_empty() {
        return Err(ReconError::invalid(
            "stockpile.voxel.dump",
            "parcel_id and source_polygon_id must not be empty",
        ));
    }
    if !parcel.dump_coord_m.iter().all(|c| c.is_finite()) {
        return Err(ReconError::invalid(
            "stockpile.voxel.dump",
            "dump_coord_m must be finite",
        ));
    }
    if !(parcel.dry_tonnes.is_finite()
        && parcel.dry_tonnes > 0.0
        && parcel.grade_mean.is_finite()
        && parcel.grade_mean >= 0.0
        && parcel.grade_sd.is_finite()
        && parcel.grade_sd >= 0.0
        && parcel.sulfide_s_pct.is_finite()
        && (0.0..=100.0).contains(&parcel.sulfide_s_pct)
        && parcel.stot_pct.is_finite()
        && (0.0..=100.0).contains(&parcel.stot_pct)
        && parcel.sulfide_s_pct <= parcel.stot_pct + 1e-9
        && parcel.dumped_at_days.is_finite()
        && parcel.dumped_at_days >= 0.0)
    {
        return Err(ReconError::invalid(
            "stockpile.voxel.dump",
            "invalid dump parcel tonnes, grade, sulphur, or timestamp",
        ));
    }
    Ok(())
}

fn floor_div_index(coord_m: f64, voxel_size_m: f64) -> Result<i32, ReconError> {
    let q = (coord_m / voxel_size_m).floor();
    if !(q.is_finite() && (-1_000_000.0..=1_000_000.0).contains(&q)) {
        return Err(ReconError::invalid(
            "stockpile.voxel.coord",
            format!("voxel coordinate {coord_m} exceeds grid index range"),
        ));
    }
    Ok(q as i32)
}

fn tan_deg(deg: f64) -> f64 {
    let rad = deg * (std::f64::consts::PI / 180.0);
    let (s, c) = det::sin_cos(rad);
    s / c
}
