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
use fmine_units::{Contained, Dry, Length, Mass, Neutral, Qty};

use crate::error::ReconError;
use crate::{
    Days, Degrees, DryDensity, FactorRatio, GramsPerTonne, Percent, RatePerDay, VarianceUnit,
};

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
    pub voxel_size_m: Qty<Length>,
    /// Loose dumped dry bulk density in `t/m³` (`> 0`).
    pub bulk_density_t_per_m3: Qty<DryDensity>,
    /// Angle of repose in degrees (`15.0..=60.0`; governs talus spreading on dump).
    pub angle_of_repose_deg: Qty<Degrees>,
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
        let vs = self.voxel_size_m.value();
        if !(vs.is_finite() && (0.5..=25.0).contains(&vs)) {
            return Err(ReconError::invalid(
                "stockpile.voxel.voxel_size_m",
                format!("voxel_size_m ({vs}) must be in [0.5, 25.0]"),
            ));
        }
        let bd = self.bulk_density_t_per_m3.value();
        if !(bd.is_finite() && bd > 0.0) {
            return Err(ReconError::invalid(
                "stockpile.voxel.bulk_density_t_per_m3",
                format!("bulk_density_t_per_m3 ({bd}) must be finite and > 0"),
            ));
        }
        let deg = self.angle_of_repose_deg.value();
        if !(deg.is_finite() && (15.0..=60.0).contains(&deg)) {
            return Err(ReconError::invalid(
                "stockpile.voxel.angle_of_repose_deg",
                format!("angle_of_repose_deg ({deg}) must be in [15.0, 60.0]"),
            ));
        }
        Ok(())
    }

    /// Maximum dry tonnes held by one fully packed cubic voxel.
    #[must_use]
    fn voxel_capacity_tonnes(&self) -> f64 {
        let vs = self.voxel_size_m.value();
        vs * vs * vs * self.bulk_density_t_per_m3.value()
    }
}

/// One FMS truck-dump parcel routed onto the 3D stockpile voxel twin (`E194`, §20.8).
#[derive(Clone, Debug, PartialEq)]
pub struct DumpParcel {
    pub parcel_id: String,
    /// Source grade-control polygon or majority block ID (`E194`).
    pub source_polygon_id: String,
    /// FMS dump coordinate `[east_m, north_m, base_z_m]`.
    pub dump_coord_m: [Qty<Length>; 3],
    /// Dry ore mass placed by this dump (`> 0`).
    pub dry_tonnes: Qty<Mass, Dry>,
    /// Grade-control grade mean (e.g. `g/t Au`, `>= 0`).
    pub grade_mean: Qty<GramsPerTonne>,
    /// Grade-control grade standard deviation (`>= 0`).
    pub grade_sd: Qty<GramsPerTonne>,
    /// Initial reactive sulfide sulphur content `S²⁻` in weight percent `[0, 100]`.
    pub sulfide_s_pct: Qty<Percent>,
    /// Total sulphur content `S_tot` in weight percent `[0, 100]` (`>= sulfide_s_pct`).
    pub stot_pct: Qty<Percent>,
    /// Dump timestamp in days (`>= 0`).
    pub dumped_at_days: Qty<Days>,
}

/// Kinetic parameters for per-voxel sulfide oxidation exposure `theta_ox(v, t)` (§20.8).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OxidationKineticsSpec {
    /// Base first-order sulfide oxidation rate `r_0` (`day^-1`, `>= 0`).
    pub base_rate_per_day: Qty<RatePerDay>,
    /// Dimensionless temperature multiplier `f_T(T)` (`> 0`).
    pub temperature_factor: Qty<Neutral>,
    /// Surface oxygen availability multiplier `f_O2` (`> 0`).
    pub oxygen_availability_factor: Qty<Neutral>,
    /// E-folding burial-depth attenuation length in metres (`> 0`, surface oxidizes faster than core).
    pub surface_depth_decay_m: Qty<Length>,
}

impl OxidationKineticsSpec {
    /// Validate positive finite kinetics parameters.
    pub fn validate(&self) -> Result<(), ReconError> {
        let rate = self.base_rate_per_day.value();
        let tf = self.temperature_factor.value();
        let o2 = self.oxygen_availability_factor.value();
        let decay = self.surface_depth_decay_m.value();
        if !(rate.is_finite()
            && rate >= 0.0
            && tf.is_finite()
            && tf > 0.0
            && o2.is_finite()
            && o2 > 0.0
            && decay.is_finite()
            && decay > 0.0)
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
    pub target_days: Qty<Days>,
    pub kinetics: OxidationKineticsSpec,
}

/// Cortez-style (`E194`) sonic-drill vertical intercept conditioning voxel grade & oxidation posteriors.
#[derive(Clone, Debug, PartialEq)]
pub struct SonicDrillIntercept {
    pub hole_id: String,
    pub collar_xy_m: [Qty<Length>; 2],
    pub z_from_m: Qty<Length>,
    pub z_to_m: Qty<Length>,
    pub measured_grade: Qty<GramsPerTonne>,
    pub assay_sd: Qty<GramsPerTonne>,
    pub measured_theta_ox: Option<Qty<Neutral>>,
    pub theta_ox_sd: Option<Qty<Neutral>>,
}

/// Result of conditioning voxels along a sonic-drill intercept.
#[derive(Clone, Debug, PartialEq)]
pub struct SonicConditioningResult {
    pub hole_id: String,
    pub conditioned_voxels: usize,
    pub mean_grade_variance_reduction: Qty<Neutral>,
}

/// Request to reconcile voxel dry tonnages to a volumetric survey without collapsing grade uncertainty.
#[derive(Clone, Debug, PartialEq)]
pub struct VolumetricSurveyUpdate {
    pub survey_id: String,
    pub surveyed_dry_tonnes: Qty<Mass, Dry>,
}

/// Result of reconciling active voxel dry tonnages to a volumetric survey (`E194`).
#[derive(Clone, Debug, PartialEq)]
pub struct VolumetricSurveyResult {
    pub survey_id: String,
    pub prior_tonnes: Qty<Mass, Dry>,
    pub surveyed_dry_tonnes: Qty<Mass, Dry>,
    pub scale_factor: Qty<FactorRatio>,
    pub active_voxels: u64,
    pub digest_hex: String,
}

/// Request to extract a 3D loader reclaim cut `[min_m, max_m]` at `reclaim_at_days`.
#[derive(Clone, Debug, PartialEq)]
pub struct ReclaimCutSpec {
    pub cut_id: String,
    pub min_m: [Qty<Length>; 3],
    pub max_m: [Qty<Length>; 3],
    pub reclaim_at_days: Qty<Days>,
    pub kinetics: Option<OxidationKineticsSpec>,
    pub recovery_card: Option<SulfurDegradationCard>,
    pub stot_pct_sd: Qty<Percent>,
    pub corg_pct_mean: Qty<Percent>,
}

/// Extracted parcel-mix, grade posterior, oxidation exposure, and degraded recovery for one reclaim cut.
#[derive(Clone, Debug, PartialEq)]
pub struct ReclaimCutResult {
    pub cut_id: String,
    pub reclaimed_voxels: usize,
    pub reclaimed_tonnes: Qty<Mass, Dry>,
    pub reclaimed_metal_t_gt: Qty<Mass, Dry, Contained>,
    pub reclaim_grade_mean: Qty<GramsPerTonne>,
    pub reclaim_grade_sd: Qty<GramsPerTonne>,
    pub mean_age_days: Qty<Days>,
    pub mean_oxidation_exposure_theta: Qty<Neutral>,
    pub max_oxidation_exposure_theta: Qty<Neutral>,
    pub source_polygon_shares: BTreeMap<String, Qty<FactorRatio>>,
    pub degraded_recovery: Option<StockpileMetallurgicalState>,
    pub remaining_active_voxels: u64,
    pub remaining_tonnes: Qty<Mass, Dry>,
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
    pub dry_tonnes: Qty<Mass, Dry>,
    pub grade_mean: Qty<GramsPerTonne>,
    pub grade_var: Qty<VarianceUnit>,
    pub sulfide_s_pct_initial: Qty<Percent>,
    pub sulfide_s_pct_remaining: Qty<Percent>,
    pub stot_pct: Qty<Percent>,
    pub dumped_at_days: Qty<Days>,
    pub oxidation_exposure_theta: Qty<Neutral>,
    pub theta_ox_var: Qty<VarianceUnit>,
    pub source_tonnes: BTreeMap<String, Qty<Mass, Dry>>,
    pub sonic_conditioned: bool,
}

/// Summary snapshot of the current 3D stockpile voxel twin.
#[derive(Clone, Debug, PartialEq)]
pub struct StockpileVoxelSummary {
    pub stockpile_id: String,
    pub current_days: Qty<Days>,
    pub active_voxels: u64,
    pub total_tonnes: Qty<Mass, Dry>,
    pub total_metal_t_gt: Qty<Mass, Dry, Contained>,
    pub mean_grade: Qty<GramsPerTonne>,
    pub grade_sd: Qty<GramsPerTonne>,
    pub mean_oxidation_exposure_theta: Qty<Neutral>,
    pub max_height_m: Qty<Length>,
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
        let dumped_at = parcel.dumped_at_days.value();
        if dumped_at < self.current_days {
            return Err(ReconError::invalid(
                "stockpile.voxel.dumped_at_days",
                format!(
                    "dump timestamp {dumped_at} precedes twin clock {}",
                    self.current_days
                ),
            ));
        }
        let voxel_size = self.spec.voxel_size_m.value();
        let ix0 = floor_div_index(parcel.dump_coord_m[0].value(), voxel_size)?;
        let iy0 = floor_div_index(parcel.dump_coord_m[1].value(), voxel_size)?;
        let cap = self.spec.voxel_capacity_tonnes();
        let tan_repose = tan_deg(self.spec.angle_of_repose_deg.value());
        let max_ortho_step = (tan_repose.floor() as i32).max(1);
        let max_diag_step = ((tan_repose * det::sqrt(2.0)).floor() as i32).max(1);

        let parcel_tonnes = parcel.dry_tonnes.value();
        let max_new_voxels = (parcel_tonnes / cap).ceil() as usize + 2;
        if self.slots.len().saturating_add(max_new_voxels) > MAX_VOXELS {
            return Err(ReconError::invalid(
                "stockpile.voxel.capacity",
                format!(
                    "dump parcel '{}' would exceed maximum {MAX_VOXELS} allocated voxels",
                    parcel.parcel_id
                ),
            ));
        }

        let mut remaining = parcel_tonnes;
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
                (cap - self.slots[(existing_idx - 1) as usize].dry_tonnes.value()).max(0.0)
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

        self.current_days = dumped_at;
        Ok(touched.len())
    }

    /// Integrate per-voxel sulfide oxidation exposure `theta_ox(v, t)` up to `req.target_days` (§20.8).
    pub fn advance_oxidation(&mut self, req: &OxidationAdvanceRequest) -> Result<(), ReconError> {
        req.kinetics.validate()?;
        let target_days = req.target_days.value();
        if !target_days.is_finite() || target_days < self.current_days {
            return Err(ReconError::invalid(
                "stockpile.voxel.target_days",
                format!(
                    "target_days ({target_days}) must be finite and >= current clock ({})",
                    self.current_days
                ),
            ));
        }
        let dt = target_days - self.current_days;
        if dt == 0.0 {
            return Ok(());
        }

        let voxel_size = self.spec.voxel_size_m.value();
        let o2_avail = req.kinetics.oxygen_availability_factor.value();
        let depth_decay = req.kinetics.surface_depth_decay_m.value();
        let base_rate = req.kinetics.base_rate_per_day.value();
        let temp_factor = req.kinetics.temperature_factor.value();
        let active_coords: Vec<([i32; 3], u32)> = self.grid.iter_active().collect();
        for (coord, slot_idx) in active_coords {
            if slot_idx == 0 {
                continue;
            }
            let top_z = self.column_top_z(coord[0], coord[1]);
            let depth_layers = (top_z - coord[2]).max(0) as f64;
            let depth_m = (depth_layers + 0.5) * voxel_size;
            let o2_eff = o2_avail * det::exp(-depth_m / depth_decay);
            let k_eff = base_rate * temp_factor * o2_eff;

            let slot = &mut self.slots[(slot_idx - 1) as usize];
            let s_prev = slot.sulfide_s_pct_remaining.value();
            let s_next = s_prev * det::exp(-k_eff * dt);
            let delta_theta = (s_prev - s_next).max(0.0) / 100.0;
            slot.sulfide_s_pct_remaining = Qty::new(s_next);
            slot.oxidation_exposure_theta =
                Qty::new(slot.oxidation_exposure_theta.value() + delta_theta);
        }

        self.current_days = target_days;
        Ok(())
    }

    /// Condition voxels intersected by a vertical sonic-drill intercept (`E194`) via exact
    /// Gaussian conjugate updating without collapsing unconditioned voxels' variance.
    pub fn apply_sonic_drill_intercept(
        &mut self,
        intercept: &SonicDrillIntercept,
    ) -> Result<SonicConditioningResult, ReconError> {
        let cx_m = intercept.collar_xy_m[0].value();
        let cy_m = intercept.collar_xy_m[1].value();
        let z_from = intercept.z_from_m.value();
        let z_to = intercept.z_to_m.value();
        let meas_grade = intercept.measured_grade.value();
        let assay_sd = intercept.assay_sd.value();
        if intercept.hole_id.trim().is_empty()
            || !cx_m.is_finite()
            || !cy_m.is_finite()
            || !z_from.is_finite()
            || !z_to.is_finite()
            || z_from >= z_to
            || !meas_grade.is_finite()
            || meas_grade < 0.0
            || !assay_sd.is_finite()
            || assay_sd <= 0.0
        {
            return Err(ReconError::invalid(
                "stockpile.voxel.sonic_intercept",
                "invalid sonic-drill intercept coordinates, depth interval, grade, or assay_sd",
            ));
        }
        let ox_pair = match (intercept.measured_theta_ox, intercept.theta_ox_sd) {
            (Some(ox), Some(ox_sd)) => {
                let ox_v = ox.value();
                let ox_sd_v = ox_sd.value();
                if !(ox_v.is_finite()
                    && (0.0..=1.0).contains(&ox_v)
                    && ox_sd_v.is_finite()
                    && ox_sd_v > 0.0)
                {
                    return Err(ReconError::invalid(
                        "stockpile.voxel.sonic_intercept",
                        "invalid measured_theta_ox or theta_ox_sd",
                    ));
                }
                Some((ox_v, ox_sd_v))
            }
            (None, None) => None,
            _ => {
                return Err(ReconError::invalid(
                    "stockpile.voxel.sonic_intercept",
                    "measured_theta_ox and theta_ox_sd must be either both present or both absent",
                ));
            }
        };

        let voxel_size = self.spec.voxel_size_m.value();
        let ix = floor_div_index(cx_m, voxel_size)?;
        let iy = floor_div_index(cy_m, voxel_size)?;
        let obs_var = assay_sd * assay_sd;

        let active_coords: Vec<([i32; 3], u32)> = self.grid.iter_active().collect();
        let mut conditioned_voxels = 0usize;
        let mut var_red_sum = 0.0_f64;

        for (coord, slot_idx) in active_coords {
            if slot_idx == 0 || coord[0] != ix || coord[1] != iy {
                continue;
            }
            let z_lo = f64::from(coord[2]) * voxel_size;
            let z_hi = z_lo + voxel_size;
            if z_hi <= z_from || z_lo >= z_to {
                continue;
            }

            let slot = &mut self.slots[(slot_idx - 1) as usize];
            let prior_var = slot.grade_var.value();
            if prior_var > 0.0 {
                let post_var = 1.0 / (1.0 / prior_var + 1.0 / obs_var);
                let post_mean =
                    post_var * (slot.grade_mean.value() / prior_var + meas_grade / obs_var);
                var_red_sum += (1.0 - post_var / prior_var).clamp(0.0, 1.0);
                slot.grade_mean = Qty::new(post_mean.max(0.0));
                slot.grade_var = Qty::new(post_var);
            }
            if let Some((ox, ox_sd)) = ox_pair {
                let ox_obs_var = ox_sd * ox_sd;
                let ox_prior_var = slot.theta_ox_var.value().max(1e-6);
                let ox_post_var = 1.0 / (1.0 / ox_prior_var + 1.0 / ox_obs_var);
                let ox_post_mean = ox_post_var
                    * (slot.oxidation_exposure_theta.value() / ox_prior_var + ox / ox_obs_var);
                slot.oxidation_exposure_theta = Qty::new(ox_post_mean.clamp(0.0, 1.0));
                slot.theta_ox_var = Qty::new(ox_post_var);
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
            mean_grade_variance_reduction: Qty::new(mean_grade_variance_reduction),
        })
    }

    /// Reconcile active voxel tonnages proportionally to a volumetric survey (`E194`),
    /// resetting tonnage while strictly preserving every voxel's `grade_mean` and `grade_var`.
    pub fn apply_volumetric_survey_tonnes(
        &mut self,
        survey: &VolumetricSurveyUpdate,
    ) -> Result<VolumetricSurveyResult, ReconError> {
        let surveyed_t = survey.surveyed_dry_tonnes.value();
        if survey.survey_id.trim().is_empty() || !surveyed_t.is_finite() || surveyed_t <= 0.0 {
            return Err(ReconError::invalid(
                "stockpile.voxel.survey",
                "volumetric survey requires a non-empty survey_id and strictly positive tonnes",
            ));
        }
        let active: Vec<u32> = self.grid.iter_active().map(|(_, idx)| idx).collect();
        let current_t: f64 = active
            .iter()
            .filter(|&&idx| idx > 0)
            .map(|&idx| self.slots[(idx - 1) as usize].dry_tonnes.value())
            .sum();
        if !(current_t.is_finite() && current_t > 0.0) {
            return Err(ReconError::invalid(
                "stockpile.voxel.survey",
                "cannot apply volumetric survey to an empty voxel twin",
            ));
        }
        let scale = surveyed_t / current_t;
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
            slot.dry_tonnes = Qty::new(slot.dry_tonnes.value() * scale);
            for v in slot.source_tonnes.values_mut() {
                *v = Qty::new(v.value() * scale);
            }
        }
        let active_voxels = self.grid.active_count();
        let mut enc = Encoder::new_frame(*b"VSRV", 1);
        enc.put_str(&self.spec.stockpile_id);
        enc.put_str(&survey.survey_id);
        enc.put_u64(active_voxels);
        enc.put_u64(current_t.to_bits());
        enc.put_u64(surveyed_t.to_bits());
        enc.put_u64(scale.to_bits());
        let digest_hex = blake3_hash(&enc.finish()).to_hex();

        Ok(VolumetricSurveyResult {
            survey_id: survey.survey_id.clone(),
            prior_tonnes: Qty::new(current_t),
            surveyed_dry_tonnes: survey.surveyed_dry_tonnes,
            scale_factor: Qty::new(scale),
            active_voxels,
            digest_hex,
        })
    }

    /// Extract a 3D reclaim cut `[min_m, max_m]`, deactivating removed voxels in `VdbGrid`,
    /// propagating exact parcel-mix grade posterior `(mean, sd)`, age, oxidation exposure,
    /// source-polygon shares, and optional `SulfurDegradationCard` degraded recovery (`§20.8`).
    /// Atomic on error: validates kinetics, cut intersection, and recovery card before mutating state.
    pub fn reclaim_cut(&mut self, cut: &ReclaimCutSpec) -> Result<ReclaimCutResult, ReconError> {
        let reclaim_at = cut.reclaim_at_days.value();
        if cut.cut_id.trim().is_empty() || !reclaim_at.is_finite() || reclaim_at < self.current_days
        {
            return Err(ReconError::invalid(
                "stockpile.voxel.reclaim_cut",
                "reclaim cut requires non-empty cut_id and reclaim_at_days >= twin clock",
            ));
        }
        for axis in 0..3 {
            let lo = cut.min_m[axis].value();
            let hi = cut.max_m[axis].value();
            if !(lo.is_finite() && hi.is_finite() && lo < hi) {
                return Err(ReconError::invalid(
                    "stockpile.voxel.reclaim_cut",
                    format!("invalid reclaim bounding box on axis {axis}"),
                ));
            }
        }
        if let Some(kinetics) = cut.kinetics {
            kinetics.validate()?;
        }

        let voxel_size = self.spec.voxel_size_m.value();
        let active: Vec<([i32; 3], u32)> = self.grid.iter_active().collect();
        let mut selected: Vec<([i32; 3], u32)> = Vec::new();
        for (coord, idx) in active {
            if idx == 0 {
                continue;
            }
            let cx = (f64::from(coord[0]) + 0.5) * voxel_size;
            let cy = (f64::from(coord[1]) + 0.5) * voxel_size;
            let cz = (f64::from(coord[2]) + 0.5) * voxel_size;
            if cx >= cut.min_m[0].value()
                && cx <= cut.max_m[0].value()
                && cy >= cut.min_m[1].value()
                && cy <= cut.max_m[1].value()
                && cz >= cut.min_m[2].value()
                && cz <= cut.max_m[2].value()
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
        let dt = reclaim_at - self.current_days;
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
                let depth_m = (depth_layers + 0.5) * voxel_size;
                let o2_eff = kinetics.oxygen_availability_factor.value()
                    * det::exp(-depth_m / kinetics.surface_depth_decay_m.value());
                let k_eff = kinetics.base_rate_per_day.value()
                    * kinetics.temperature_factor.value()
                    * o2_eff;
                let s_prev = slot.sulfide_s_pct_remaining.value();
                let s_next = s_prev * det::exp(-k_eff * dt);
                slot.oxidation_exposure_theta.value() + (s_prev - s_next).max(0.0) / 100.0
            } else {
                slot.oxidation_exposure_theta.value()
            };
            let st = slot.dry_tonnes.value();
            total_t += st;
            total_metal += st * slot.grade_mean.value();
            age_num += st * (reclaim_at - slot.dumped_at_days.value()).max(0.0);
            ox_num += st * projected_ox;
            if projected_ox > max_ox {
                max_ox = projected_ox;
            }
            stot_num += st * slot.stot_pct.value();
            sulf_init_num += st * slot.sulfide_s_pct_initial.value();
            for (poly, mt) in &slot.source_tonnes {
                *source_totals.entry(poly.clone()).or_insert(0.0) += mt.value();
            }
        }

        // Exact independent voxel grade variance propagation: Var(sum w_i g_i) = sum w_i^2 var_i.
        let mut grade_var_sum = 0.0_f64;
        for &(_, idx) in &selected {
            let slot = &self.slots[(idx - 1) as usize];
            let w = slot.dry_tonnes.value() / total_t;
            grade_var_sum += w * w * slot.grade_var.value();
        }
        let reclaim_grade_mean = total_metal / total_t;
        let reclaim_grade_sd = det::sqrt(grade_var_sum.max(0.0));
        let mean_age_days = age_num / total_t;
        let mean_ox = ox_num / total_t;
        let source_polygon_shares: BTreeMap<String, Qty<FactorRatio>> = source_totals
            .into_iter()
            .map(|(k, v)| (k, Qty::new(v / total_t)))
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
                    stot_pct_mean: Qty::new(stot_mean),
                    stot_pct_sd: cut.stot_pct_sd,
                    sulfide_s_pct_mean: Qty::new(sulf_arg),
                    corg_pct_mean: cut.corg_pct_mean,
                    exposure_days: Qty::new(days_arg),
                    oxidation_rate_per_day: Qty::new(effective_rate),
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
            self.current_days = reclaim_at;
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
            .map(|(_, idx)| self.slots[(idx - 1) as usize].dry_tonnes.value())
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
            enc.put_u64(share.value().to_bits());
        }
        enc.put_u64(remaining_active_voxels);
        let digest_hex = blake3_hash(&enc.finish()).to_hex();

        Ok(ReclaimCutResult {
            cut_id: cut.cut_id.clone(),
            reclaimed_voxels: selected.len(),
            reclaimed_tonnes: Qty::new(total_t),
            reclaimed_metal_t_gt: Qty::new(total_metal),
            reclaim_grade_mean: Qty::new(reclaim_grade_mean),
            reclaim_grade_sd: Qty::new(reclaim_grade_sd),
            mean_age_days: Qty::new(mean_age_days),
            mean_oxidation_exposure_theta: Qty::new(mean_ox),
            max_oxidation_exposure_theta: Qty::new(max_ox),
            source_polygon_shares,
            degraded_recovery,
            remaining_active_voxels,
            remaining_tonnes: Qty::new(remaining_tonnes),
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
            let st = slot.dry_tonnes.value();
            total_t += st;
            total_metal += st * slot.grade_mean.value();
            ox_num += st * slot.oxidation_exposure_theta.value();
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
                let w = slot.dry_tonnes.value() / total_t;
                gv += w * w * slot.grade_var.value();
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
            f64::from(max_z + 1) * self.spec.voxel_size_m.value()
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
            current_days: Qty::new(self.current_days),
            active_voxels,
            total_tonnes: Qty::new(total_t),
            total_metal_t_gt: Qty::new(total_metal),
            mean_grade: Qty::new(mean_grade),
            grade_sd: Qty::new(grade_sd),
            mean_oxidation_exposure_theta: Qty::new(mean_ox),
            max_height_m: Qty::new(max_height_m),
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
        if idx > 0 && self.slots[(idx - 1) as usize].dry_tonnes.value() + 1e-9 * cap < cap {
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
        let p_grade = parcel.grade_mean.value();
        let p_grade_sd = parcel.grade_sd.value();
        let p_sulf = parcel.sulfide_s_pct.value();
        let p_stot = parcel.stot_pct.value();
        let p_days = parcel.dumped_at_days.value();
        if existing_idx == 0 {
            if self.slots.len() >= MAX_VOXELS {
                return Err(ReconError::invalid(
                    "stockpile.voxel.capacity",
                    format!("voxel twin exceeded maximum {MAX_VOXELS} allocated voxels"),
                ));
            }
            let mut source_tonnes = BTreeMap::new();
            source_tonnes.insert(parcel.source_polygon_id.clone(), Qty::new(mass_t));
            self.slots.push(VoxelParcelState {
                coord,
                dry_tonnes: Qty::new(mass_t),
                grade_mean: parcel.grade_mean,
                grade_var: Qty::new(p_grade_sd * p_grade_sd),
                sulfide_s_pct_initial: parcel.sulfide_s_pct,
                sulfide_s_pct_remaining: parcel.sulfide_s_pct,
                stot_pct: parcel.stot_pct,
                dumped_at_days: parcel.dumped_at_days,
                oxidation_exposure_theta: Qty::new(0.0),
                theta_ox_var: Qty::new(1e-4),
                source_tonnes,
                sonic_conditioned: false,
            });
            let slot_id = self.slots.len() as u32;
            self.grid.set(coord, slot_id);
        } else {
            let slot = &mut self.slots[(existing_idx - 1) as usize];
            let old_t = slot.dry_tonnes.value();
            let new_t = old_t + mass_t;
            let w_old = old_t / new_t;
            let w_new = mass_t / new_t;
            slot.grade_mean = Qty::new(w_old * slot.grade_mean.value() + w_new * p_grade);
            slot.grade_var = Qty::new(
                w_old * w_old * slot.grade_var.value() + w_new * w_new * (p_grade_sd * p_grade_sd),
            );
            slot.sulfide_s_pct_initial =
                Qty::new(w_old * slot.sulfide_s_pct_initial.value() + w_new * p_sulf);
            slot.sulfide_s_pct_remaining =
                Qty::new(w_old * slot.sulfide_s_pct_remaining.value() + w_new * p_sulf);
            slot.stot_pct = Qty::new(w_old * slot.stot_pct.value() + w_new * p_stot);
            slot.dumped_at_days = Qty::new(w_old * slot.dumped_at_days.value() + w_new * p_days);
            slot.oxidation_exposure_theta = Qty::new(slot.oxidation_exposure_theta.value() * w_old);
            slot.dry_tonnes = Qty::new(new_t);
            let entry = slot
                .source_tonnes
                .entry(parcel.source_polygon_id.clone())
                .or_insert(Qty::new(0.0));
            *entry = Qty::new(entry.value() + mass_t);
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
    pub crusher_in_kt: Qty<Mass, Dry>,
    pub crusher_in_grade_g_per_t: Qty<GramsPerTonne>,
    pub mill_out_kt: Qty<Mass, Dry>,
    pub mill_out_grade_g_per_t: Qty<GramsPerTonne>,
}

/// Multi-month plant coarse-ore cone balance request carrying opening cone state explicitly (`E666`).
#[derive(Clone, Debug, PartialEq)]
pub struct PlantConeScheduleRequest {
    pub site_id: String,
    pub opening_cone_kt: Qty<Mass, Dry>,
    pub opening_cone_grade_g_per_t: Qty<GramsPerTonne>,
    pub months: Vec<PlantConeMonthInput>,
}

/// Per-month rolled-forward cone inventory state (`kt`, `koz`, implied grade `g/t`).
#[derive(Clone, Debug, PartialEq)]
pub struct PlantConeMonthState {
    pub period_id: String,
    pub opening_kt: Qty<Mass, Dry>,
    pub opening_koz: Qty<Mass, Dry, Contained>,
    pub closing_kt: Qty<Mass, Dry>,
    pub closing_koz: Qty<Mass, Dry, Contained>,
    pub closing_grade_g_per_t: Qty<GramsPerTonne>,
    pub delta_kt: Qty<Mass, Dry>,
    pub delta_koz: Qty<Mass, Dry, Contained>,
}

/// Complete rolled-forward plant coarse-ore cone latent balance (`BD-312`, `E666`).
#[derive(Clone, Debug, PartialEq)]
pub struct PlantConeScheduleResult {
    pub site_id: String,
    pub months: Vec<PlantConeMonthState>,
    pub total_delta_kt: Qty<Mass, Dry>,
    pub total_delta_koz: Qty<Mass, Dry, Contained>,
    pub final_cone_kt: Qty<Mass, Dry>,
    pub final_cone_grade_g_per_t: Qty<GramsPerTonne>,
    pub digest_hex: String,
}

/// Roll a plant coarse-ore surge cone forward across monthly balances without plugs (`BD-312`, `E666`).
/// Refuses any negative closing cone tonnage or metal (`FMINE-REF-109`).
pub fn simulate_plant_cone_balance(
    req: &PlantConeScheduleRequest,
) -> Result<PlantConeScheduleResult, ReconError> {
    let open_kt = req.opening_cone_kt.value();
    let open_g = req.opening_cone_grade_g_per_t.value();
    if req.site_id.trim().is_empty()
        || req.months.is_empty()
        || !(open_kt.is_finite() && open_kt >= 0.0 && open_g.is_finite() && open_g >= 0.0)
    {
        return Err(ReconError::invalid(
            "stockpile.cone",
            "invalid site_id, empty months, or negative opening cone state",
        ));
    }
    let mut cur_kt = open_kt;
    let mut cur_koz = open_kt * open_g / GRAMS_PER_TROY_OZ;
    let open_koz_initial = cur_koz;
    let mut states = Vec::with_capacity(req.months.len());

    for m in &req.months {
        let cr_kt = m.crusher_in_kt.value();
        let cr_g = m.crusher_in_grade_g_per_t.value();
        let ml_kt = m.mill_out_kt.value();
        let ml_g = m.mill_out_grade_g_per_t.value();
        if m.period_id.trim().is_empty()
            || !(cr_kt.is_finite()
                && cr_kt >= 0.0
                && cr_g.is_finite()
                && cr_g >= 0.0
                && ml_kt.is_finite()
                && ml_kt >= 0.0
                && ml_g.is_finite()
                && ml_g >= 0.0)
        {
            return Err(ReconError::invalid(
                "stockpile.cone.month",
                format!("invalid flow inputs for period '{}'", m.period_id),
            ));
        }
        let in_koz = cr_kt * cr_g / GRAMS_PER_TROY_OZ;
        let out_koz = ml_kt * ml_g / GRAMS_PER_TROY_OZ;
        let next_kt = cur_kt + cr_kt - ml_kt;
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
            opening_kt: Qty::new(cur_kt),
            opening_koz: Qty::new(cur_koz),
            closing_kt: Qty::new(next_kt),
            closing_koz: Qty::new(next_koz),
            closing_grade_g_per_t: Qty::new(closing_grade),
            delta_kt: Qty::new(next_kt - cur_kt),
            delta_koz: Qty::new(next_koz - cur_koz),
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
        enc.put_u64(st.closing_kt.value().to_bits());
        enc.put_u64(st.closing_koz.value().to_bits());
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(PlantConeScheduleResult {
        site_id: req.site_id.clone(),
        months: states,
        total_delta_kt: Qty::new(cur_kt - open_kt),
        total_delta_koz: Qty::new(cur_koz - open_koz_initial),
        final_cone_kt: Qty::new(cur_kt),
        final_cone_grade_g_per_t: Qty::new(final_grade),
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
    pub placed_metal_oz: Qty<Mass, Dry, Contained>,
    /// Ultimate leachable recovery fraction `R_inf` in `(0, 1]`.
    pub ultimate_recovery: Qty<FactorRatio>,
    /// Irrigation start day `t_{0,l,c}` (`>= 0`).
    pub irrigation_start_day: Qty<Days>,
    /// Instantaneous bypass channeling fraction `alpha` in `[0, 1)`.
    pub bypass_fraction: Qty<FactorRatio>,
    /// Dead-volume fraction `beta` in `[0, 1)` (effective residence time `tau_bar = (1 - beta) * tau_0`).
    pub dead_volume_fraction: Qty<FactorRatio>,
    /// Number of CSTR percolation tanks in series `N` in `1..=32`.
    pub n_tanks: u32,
    /// Nominal residence time `tau_0 = V / Q_nom` in days (`> 0`).
    pub nominal_residence_days: Qty<Days>,
}

/// Request to run 3D heap-leach lift/cell impulse-response percolation convolution (`BD-312`, §20.8).
#[derive(Clone, Debug, PartialEq)]
pub struct HeapPercolationRequest {
    pub pad_id: String,
    pub cells: Vec<HeapLiftCellSpec>,
    pub time_step_days: Qty<Days>,
    pub horizon_days: Qty<Days>,
    /// Optional per-step relative irrigation flow `q_k = Q(t_k) / Q_nom >= 0`; when provided,
    /// convolution runs in exact throughput-volume coordinates `theta(t) = integral q(tau) dtau`.
    pub irrigation_flow_schedule: Option<Vec<Qty<Neutral>>>,
}

/// Time-series PLS metal rate and exact recoverable-metal conservation over the pad (`BD-312`).
#[derive(Clone, Debug, PartialEq)]
pub struct HeapPercolationResult {
    pub pad_id: String,
    pub time_days: Vec<Qty<Days>>,
    pub throughput_volume_days: Vec<Qty<Days>>,
    pub pls_metal_rate_oz_per_day: Vec<Qty<RatePerDay>>,
    pub cumulative_leached_oz: Vec<Qty<Mass, Dry, Contained>>,
    pub remaining_recoverable_oz: Vec<Qty<Mass, Dry, Contained>>,
    pub total_recoverable_oz: Qty<Mass, Dry, Contained>,
    pub final_leached_oz: Qty<Mass, Dry, Contained>,
    pub final_remaining_oz: Qty<Mass, Dry, Contained>,
    pub conservation_residual_oz: Qty<Mass, Dry, Contained>,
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
    let dt_days = req.time_step_days.value();
    let horizon_days = req.horizon_days.value();
    if req.pad_id.trim().is_empty()
        || req.cells.is_empty()
        || req.cells.len() > MAX_PERCOLATION_CELLS
        || !(dt_days.is_finite()
            && dt_days > 0.0
            && horizon_days.is_finite()
            && horizon_days >= dt_days)
    {
        return Err(ReconError::invalid(
            "stockpile.heap.percolation",
            "invalid pad_id, cell count, time_step_days, or horizon_days",
        ));
    }

    let n_steps_f = (horizon_days / dt_days).ceil();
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
            let raw: Vec<f64> = sched.iter().map(|q| q.value()).collect();
            if raw.len() != n_steps || raw.iter().any(|&q| !q.is_finite() || q < 0.0) {
                return Err(ReconError::invalid(
                    "stockpile.heap.flow_schedule",
                    format!(
                        "irrigation_flow_schedule must have length {n_steps} with finite nonnegative flows"
                    ),
                ));
            }
            raw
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
        let placed = cell.placed_metal_oz.value();
        let ult_rec = cell.ultimate_recovery.value();
        let start_day = cell.irrigation_start_day.value();
        let bypass = cell.bypass_fraction.value();
        let dead_vol = cell.dead_volume_fraction.value();
        let nom_res = cell.nominal_residence_days.value();
        if cell.lift_index == 0
            || cell.n_tanks == 0
            || cell.n_tanks > 32
            || !(placed.is_finite()
                && placed > 0.0
                && ult_rec.is_finite()
                && ult_rec > 0.0
                && ult_rec <= 1.0
                && start_day.is_finite()
                && start_day >= 0.0
                && bypass.is_finite()
                && (0.0..1.0).contains(&bypass)
                && dead_vol.is_finite()
                && (0.0..1.0).contains(&dead_vol)
                && nom_res.is_finite()
                && nom_res > 0.0)
        {
            return Err(ReconError::invalid(
                "stockpile.heap.cell",
                format!(
                    "invalid physical parameters on heap cell '{}'",
                    cell.cell_id
                ),
            ));
        }
        total_recoverable_oz += placed * ult_rec;
    }

    // Build cumulative throughput-volume time theta[k] at step boundaries k = 0..=n_steps.
    let mut theta_edges = Vec::with_capacity(n_steps + 1);
    theta_edges.push(0.0_f64);
    for &q in &flows {
        let prev = theta_edges.last().copied().unwrap_or(0.0);
        theta_edges.push(prev + q * dt_days);
    }

    let mut step_leached = vec![0.0_f64; n_steps];
    let mut total_final_remaining = 0.0_f64;

    for cell in &req.cells {
        let placed = cell.placed_metal_oz.value();
        let ult_rec = cell.ultimate_recovery.value();
        let bypass = cell.bypass_fraction.value();
        let dead_vol = cell.dead_volume_fraction.value();
        let nom_res = cell.nominal_residence_days.value();
        let rec_oz = placed * ult_rec;
        let tau_bar = (1.0 - dead_vol) * nom_res;
        let rate_lambda = f64::from(cell.n_tanks) / tau_bar;

        // Interpolate throughput-volume coordinate theta_0 at irrigation_start_day.
        let t0 = cell.irrigation_start_day.value();
        let start_step = (t0 / dt_days).floor() as usize;
        if start_step >= n_steps {
            total_final_remaining += rec_oz;
            continue;
        }
        let frac = ((t0 - (start_step as f64) * dt_days) / dt_days).clamp(0.0, 1.0);
        let theta_0 = theta_edges[start_step]
            + frac * (theta_edges[start_step + 1] - theta_edges[start_step]);

        let mut cell_leached = 0.0_f64;
        let mut bypass_pending = bypass > 0.0;
        for (k, out) in step_leached.iter_mut().enumerate().skip(start_step) {
            let x_lo = (theta_edges[k] - theta_0).max(0.0);
            let x_hi = (theta_edges[k + 1] - theta_0).max(0.0);
            let bypass_part = if bypass_pending && x_hi > x_lo {
                bypass_pending = false;
                bypass
            } else {
                0.0
            };
            let matrix_part = (1.0 - bypass)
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
        time_days.push(Qty::new(((k + 1) as f64) * dt_days));
        throughput_volume_days.push(Qty::new(theta_edges[k + 1]));
        pls_metal_rate_oz_per_day.push(Qty::new(dm / dt_days));
        cumulative_leached_oz.push(Qty::new(cum));
        remaining_recoverable_oz.push(Qty::new((total_recoverable_oz - cum).max(0.0)));
    }

    let conservation_residual_oz = (cum + total_final_remaining - total_recoverable_oz).abs();
    let mut enc = Encoder::new_frame(*b"HPRC", 1);
    enc.put_str(&req.pad_id);
    enc.put_u64(req.cells.len() as u64);
    enc.put_u64(n_steps as u64);
    enc.put_u64(total_recoverable_oz.to_bits());
    enc.put_u64(cum.to_bits());
    enc.put_u64(total_final_remaining.to_bits());
    for rate in &pls_metal_rate_oz_per_day {
        enc.put_u64(rate.value().to_bits());
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(HeapPercolationResult {
        pad_id: req.pad_id.clone(),
        time_days,
        throughput_volume_days,
        pls_metal_rate_oz_per_day,
        cumulative_leached_oz,
        remaining_recoverable_oz,
        total_recoverable_oz: Qty::new(total_recoverable_oz),
        final_leached_oz: Qty::new(cum),
        final_remaining_oz: Qty::new(total_final_remaining),
        conservation_residual_oz: Qty::new(conservation_residual_oz),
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
    if !parcel.dump_coord_m.iter().all(|c| c.value().is_finite()) {
        return Err(ReconError::invalid(
            "stockpile.voxel.dump",
            "dump_coord_m must be finite",
        ));
    }
    let dry_t = parcel.dry_tonnes.value();
    let g_mean = parcel.grade_mean.value();
    let g_sd = parcel.grade_sd.value();
    let sulf = parcel.sulfide_s_pct.value();
    let stot = parcel.stot_pct.value();
    let days = parcel.dumped_at_days.value();
    if !(dry_t.is_finite()
        && dry_t > 0.0
        && g_mean.is_finite()
        && g_mean >= 0.0
        && g_sd.is_finite()
        && g_sd >= 0.0
        && sulf.is_finite()
        && (0.0..=100.0).contains(&sulf)
        && stot.is_finite()
        && (0.0..=100.0).contains(&stot)
        && sulf <= stot + 1e-9
        && days.is_finite()
        && days >= 0.0)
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
