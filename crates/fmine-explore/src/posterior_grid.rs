//! Determinism: BitwisePortable
//! Shared Layer-`K1` spatial posterior intensity grid exchanged between `fmine-infer` (`E -> K1`)
//! and `fmine-prospect` (`E -> K1`) with zero `E -> E` coupling (`NB-23.4`, `bd-s7mp.4`, `L-1`).
//!
//! Carries `L-6`-typed `Qty<...>` spatial mode log-intensity, expected undiscovered deposit counts,
//! Laplace posterior log-intensity variances/covariances, five-class detection-thinning absence
//! codes (`A0`–`A4`), Manski detection bounds `[pi_lo, pi_hi]`, and explicit [`SearchMode`]
//! separating `CoxRegional` (`NS-09` dry-hole non-transfer) from `SingleTarget` Koopman search.

use std::collections::BTreeSet;

use fmine_core::codec::Encoder;
use fmine_core::det;
use fmine_core::hash::{Digest32, blake3_hash};
pub use fmine_crs::CrsId;
use fmine_evidence::{
    AoaStatus, AssertionSource, EvidenceClass, KnowledgeState, Refusal, RefusalCode,
};
use fmine_units::{Length, Qty};

use crate::model::GeoCoord;

/// Unit marker for dimensionless posterior probabilities and Manski detection bounds in `[0, 1]` (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridProbability;

/// Unit marker for non-negative expected undiscovered deposit counts per cell (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridExpectedCount;

/// Unit marker for non-negative Laplace posterior log-intensity variance `(H^{-1})_{ii}` (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridLogVariance;

/// Unit marker for signed symmetric Laplace posterior log-intensity covariance `(H^{-1})_{ij}` (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridCovariance;

/// Unit marker for planar dual-cell area in square metres (`m^2`, `L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridArea;

/// Unit marker for log-intensity `mu_i + w*_i` at the Laplace mode (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridLogIntensity;

/// Spatial search regime governing how negative drilling updates beliefs across targets (`NS-09`,
/// `PO-LODE-6`, plan §11.5(D)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SearchMode {
    /// Regional thinned Cox point process: a dry hole at cell `i` reduces only target `i`'s
    /// undiscovered intensity and NEVER transfers probability mass to distant targets (`NS-09`).
    CoxRegional,
    /// Single-target Koopman Bayesian search: exactly one target exists in the grid (`sum p_i <= 1`);
    /// a dry hole at cell `i` renormalizes probability across remaining targets.
    SingleTarget,
}

impl SearchMode {
    #[must_use]
    const fn tag(self) -> u8 {
        match self {
            Self::CoxRegional => 1,
            Self::SingleTarget => 2,
        }
    }

    /// Stable wire string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CoxRegional => "cox_regional",
            Self::SingleTarget => "single_target",
        }
    }
}

/// Compact five-class §11.3 detection-thinning absence code attached to each posterior grid cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AbsenceCode {
    /// **A0 Not looked:** no prior intersecting effort (`KnowledgeState::NotObservable`).
    A0NotLooked,
    /// **A1 Looked, insensitive:** prior effort masked by cover (`q <= q_min`, `NotObservable`).
    A1LookedInsensitive,
    /// **A2 Looked, sensitive, nothing:** prior sensitive search found nothing (`Estimated`).
    A2LookedSensitiveNothing,
    /// **A3 Found sub-economic / observed:** known occurrence logged (`Known`).
    A3FoundSubEconomic,
    /// **A4 Effort suspected, unrecorded:** low/unknown effort digitization (`Unknown`, Manski bounds).
    A4EffortSuspectedUnrecorded,
}

impl AbsenceCode {
    #[must_use]
    const fn tag(self) -> u8 {
        match self {
            Self::A0NotLooked => 0,
            Self::A1LookedInsensitive => 1,
            Self::A2LookedSensitiveNothing => 2,
            Self::A3FoundSubEconomic => 3,
            Self::A4EffortSuspectedUnrecorded => 4,
        }
    }

    /// Exact §11.3 projection onto [`KnowledgeState`], matching `absence::AbsenceClass`.
    #[must_use]
    pub const fn knowledge_state(self) -> KnowledgeState {
        match self {
            Self::A0NotLooked | Self::A1LookedInsensitive => KnowledgeState::NotObservable,
            Self::A2LookedSensitiveNothing => KnowledgeState::Estimated,
            Self::A3FoundSubEconomic => KnowledgeState::Known,
            Self::A4EffortSuspectedUnrecorded => KnowledgeState::Unknown,
        }
    }

    /// Canonical code label (`"A0"`..`"A4"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::A0NotLooked => "A0",
            Self::A1LookedInsensitive => "A1",
            Self::A2LookedSensitiveNothing => "A2",
            Self::A3FoundSubEconomic => "A3",
            Self::A4EffortSuspectedUnrecorded => "A4",
        }
    }
}

/// One spatial target cell inside a [`SpatialIntensityGrid`].
#[derive(Debug, Clone, PartialEq)]
pub struct TargetPosteriorCell {
    /// Unique canonical target/cell identifier (e.g. `"cell-3-2"` or `"TGT-N1"`).
    pub target_id: String,
    /// Row-major mesh node index in the originating spatial discretization.
    pub cell_index: usize,
    /// Planar easting coordinate in metres (`CrsId` metric CRS).
    pub x_m: Qty<Length>,
    /// Planar northing coordinate in metres (`CrsId` metric CRS).
    pub y_m: Qty<Length>,
    /// Dual-cell support area in square metres (`> 0`).
    pub cell_area_m2: Qty<GridArea>,
    /// Posterior mode log-intensity `mu_i + w*_i`.
    pub mode_log_intensity: Qty<GridLogIntensity>,
    /// Mode expected undiscovered deposit count `a_i * (1 - pi_lo_i) * exp(mu_i + w*_i) >= 0`.
    pub expected_undiscovered_count: Qty<GridExpectedCount>,
    /// Prior presence probability in `[0, 1]` (`1 - exp(-E[N_undisc])` under `CoxRegional`,
    /// normalized target-existence probability under `SingleTarget`).
    pub prior_presence_prob: Qty<GridProbability>,
    /// Laplace posterior log-intensity variance `(H^{-1})_{ii} >= 0`.
    pub laplace_log_intensity_var: Qty<GridLogVariance>,
    /// Five-class §11.3 absence classification for this cell.
    pub absence_class: AbsenceCode,
    /// Recorded-effort lower detection bound `pi_lo in [0, 1]`.
    pub manski_pi_lo: Qty<GridProbability>,
    /// Upper detection bound admitting suspected unrecorded effort `pi_hi in [pi_lo, 1]`.
    pub manski_pi_hi: Qty<GridProbability>,
    /// Observed deposit count attributed to this cell.
    pub observed_deposits: u64,
}

impl TargetPosteriorCell {
    /// Validate physical, probability, and absence-thinning invariants on a single cell.
    pub fn validate(&self, position: usize) -> Result<(), Refusal> {
        if self.target_id.trim().is_empty() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("posterior grid cell {position}: target_id must be non-empty"),
            ));
        }
        let x = self.x_m.value();
        let y = self.y_m.value();
        let area = self.cell_area_m2.value();
        let eta = self.mode_log_intensity.value();
        let exp_undisc = self.expected_undiscovered_count.value();
        let p = self.prior_presence_prob.value();
        let var = self.laplace_log_intensity_var.value();
        let pi_lo = self.manski_pi_lo.value();
        let pi_hi = self.manski_pi_hi.value();

        if !(x.is_finite()
            && y.is_finite()
            && area.is_finite()
            && area > 0.0
            && eta.is_finite()
            && exp_undisc.is_finite()
            && exp_undisc >= 0.0
            && p.is_finite()
            && (0.0..=1.0).contains(&p)
            && var.is_finite()
            && var >= 0.0
            && pi_lo.is_finite()
            && pi_hi.is_finite()
            && (0.0..=1.0).contains(&pi_lo)
            && (0.0..=1.0).contains(&pi_hi))
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "posterior grid cell '{}' has out-of-domain or non-finite values",
                    self.target_id
                ),
            ));
        }
        if pi_lo > pi_hi + 1.0e-15 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "posterior grid cell '{}': manski_pi_lo ({pi_lo}) > manski_pi_hi ({pi_hi})",
                    self.target_id
                ),
            ));
        }
        if self.absence_class == AbsenceCode::A0NotLooked && pi_lo > 1.0e-12 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "posterior grid cell '{}': A0NotLooked requires manski_pi_lo == 0, got {pi_lo}",
                    self.target_id
                ),
            ));
        }
        Ok(())
    }
}

/// Sparse symmetric off-diagonal entry `(H^{-1})_{ab}` of the Laplace log-intensity covariance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CovarianceEntry {
    /// Strictly smaller cell index (`cell_a < cell_b`).
    pub cell_a: usize,
    /// Strictly larger cell index (`cell_b < cells.len()`).
    pub cell_b: usize,
    /// Posterior covariance `Cov(w_a, w_b)`.
    pub cov_log_intensity: Qty<GridCovariance>,
}

/// Layer-`K1` typed spatial posterior grid decoupling `fmine-infer` (`E -> K1`) from
/// `fmine-prospect` (`E -> K1`).
#[derive(Debug, Clone, PartialEq)]
pub struct SpatialIntensityGrid {
    pub grid_id: String,
    pub crs: CrsId,
    pub search_mode: SearchMode,
    pub digitized_effort_fraction: Qty<GridProbability>,
    /// BLAKE3 digest of the originating inference certificate (e.g. `LPCE` v1 digest).
    pub source_certificate_digest: Digest32,
    /// Evidence class of grid posterior outputs (never upgraded to `Measured`, `INV-006`).
    pub evidence_class: EvidenceClass,
    pub cells: Vec<TargetPosteriorCell>,
    /// Optional symmetric off-diagonal Laplace covariance entries (`cell_a < cell_b`).
    pub off_diagonal_covariances: Vec<CovarianceEntry>,
}

/// Type alias matching the `NB-23.4` interface terminology.
pub type TargetPosteriorGrid = SpatialIntensityGrid;

#[inline]
fn canon_bits(v: f64) -> u64 {
    if v == 0.0 {
        0.0_f64.to_bits()
    } else {
        v.to_bits()
    }
}

impl SpatialIntensityGrid {
    /// Validate CRS (`G-CRS-1`), unique target/cell IDs, cell domains, single-target simplex
    /// bound, and Cauchy–Schwarz covariance admissibility.
    pub fn validate(&self) -> Result<(), Refusal> {
        GeoCoord::require_metric_crs(self.crs).map_err(|e| e.to_refusal())?;
        if self.grid_id.trim().is_empty() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "SpatialIntensityGrid requires non-empty grid_id",
            ));
        }
        let dig = self.digitized_effort_fraction.value();
        if !dig.is_finite() || !(0.0..=1.0).contains(&dig) {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("digitized_effort_fraction must lie in [0, 1], got {dig}"),
            ));
        }
        if self.evidence_class == EvidenceClass::Measured {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "SpatialIntensityGrid posterior cannot carry EvidenceClass::Measured (INV-006)",
            ));
        }
        if self.cells.is_empty() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "SpatialIntensityGrid must contain at least one cell",
            ));
        }

        let mut seen_ids = BTreeSet::new();
        let mut seen_indices = BTreeSet::new();
        let mut sum_prob = 0.0_f64;
        for (pos, cell) in self.cells.iter().enumerate() {
            cell.validate(pos)?;
            if !seen_ids.insert(cell.target_id.as_str()) {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "duplicate target_id '{}' in SpatialIntensityGrid",
                        cell.target_id
                    ),
                ));
            }
            if !seen_indices.insert(cell.cell_index) {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "duplicate cell_index {} in SpatialIntensityGrid",
                        cell.cell_index
                    ),
                ));
            }
            sum_prob += cell.prior_presence_prob.value();
        }
        if self.search_mode == SearchMode::SingleTarget && sum_prob > 1.0 + 1.0e-9 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "SearchMode::SingleTarget requires sum(prior_presence_prob) <= 1, got {sum_prob}"
                ),
            ));
        }

        let n = self.cells.len();
        let mut seen_pairs = BTreeSet::new();
        for entry in &self.off_diagonal_covariances {
            if entry.cell_a >= entry.cell_b || entry.cell_b >= n {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "invalid off-diagonal covariance indices ({}, {}) for {} cells",
                        entry.cell_a, entry.cell_b, n
                    ),
                ));
            }
            if !seen_pairs.insert((entry.cell_a, entry.cell_b)) {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "duplicate off-diagonal covariance pair ({}, {})",
                        entry.cell_a, entry.cell_b
                    ),
                ));
            }
            let c = entry.cov_log_intensity.value();
            let va = self.cells[entry.cell_a].laplace_log_intensity_var.value();
            let vb = self.cells[entry.cell_b].laplace_log_intensity_var.value();
            let cs_bound = det::sqrt(va * vb);
            if !c.is_finite() || c.abs() > cs_bound + 1.0e-9 {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "off-diagonal covariance ({}, {}) = {c} violates Cauchy-Schwarz bound {cs_bound}",
                        entry.cell_a, entry.cell_b
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Number of cells in the grid.
    #[must_use]
    pub fn cell_count(&self) -> usize {
        self.cells.len()
    }

    /// Look up a cell and its slice position by canonical `target_id`.
    #[must_use]
    pub fn find_cell(&self, target_id: &str) -> Option<(usize, &TargetPosteriorCell)> {
        self.cells
            .iter()
            .enumerate()
            .find(|(_, c)| c.target_id == target_id)
    }

    /// Look up the Laplace log-intensity covariance between cells `idx_a` and `idx_b`.
    #[must_use]
    pub fn covariance_between(&self, idx_a: usize, idx_b: usize) -> Option<Qty<GridCovariance>> {
        if idx_a >= self.cells.len() || idx_b >= self.cells.len() {
            return None;
        }
        if idx_a == idx_b {
            return Some(Qty::new(
                self.cells[idx_a].laplace_log_intensity_var.value(),
            ));
        }
        let (lo, hi) = if idx_a < idx_b {
            (idx_a, idx_b)
        } else {
            (idx_b, idx_a)
        };
        self.off_diagonal_covariances
            .iter()
            .find(|e| e.cell_a == lo && e.cell_b == hi)
            .map(|e| e.cov_log_intensity)
            .or(Some(Qty::new(0.0)))
    }

    /// Compute canonical `"SPGR"` v1 BLAKE3 digest over the grid contents (`INV-010`).
    #[must_use]
    pub fn canonical_digest(&self) -> Digest32 {
        let mut enc = Encoder::new_frame(*b"SPGR", 1);
        enc.put_str(&self.grid_id);
        match self.crs {
            CrsId::Epsg4326 => {
                enc.put_u8(1);
                enc.put_u32(4326);
            }
            CrsId::Wgs84Utm { zone, north } => {
                enc.put_u8(2);
                enc.put_u8(zone);
                enc.put_u8(u8::from(north));
            }
            CrsId::MineGrid { grid_code } => {
                enc.put_u8(3);
                enc.put_u32(grid_code);
            }
        }
        enc.put_u8(self.search_mode.tag());
        let (ev_tag, ev_sub): (u8, u8) = match self.evidence_class {
            EvidenceClass::Measured => (1, 0),
            EvidenceClass::Derived => (2, 0),
            EvidenceClass::ModelledCalibrated => (3, 0),
            EvidenceClass::ModelledUncalibrated => (4, 0),
            EvidenceClass::Elicited => (5, 0),
            EvidenceClass::Transferred { aoa } => (
                6,
                match aoa {
                    AoaStatus::Outside => 1,
                    AoaStatus::NotAssessed => 2,
                    AoaStatus::Inside => 3,
                },
            ),
            EvidenceClass::Assumed => (7, 0),
            EvidenceClass::Assertion { source } => (
                8,
                match source {
                    AssertionSource::Agent => 1,
                    AssertionSource::Extraction => 2,
                    AssertionSource::Issuer => 3,
                    AssertionSource::Secondary => 4,
                },
            ),
        };
        enc.put_u8(ev_tag);
        enc.put_u8(ev_sub);
        enc.put_u64(canon_bits(self.digitized_effort_fraction.value()));
        enc.put_fixed(&self.source_certificate_digest.0);
        enc.put_u64(self.cells.len() as u64);
        for c in &self.cells {
            enc.put_str(&c.target_id);
            enc.put_u64(c.cell_index as u64);
            enc.put_u64(canon_bits(c.x_m.value()));
            enc.put_u64(canon_bits(c.y_m.value()));
            enc.put_u64(canon_bits(c.cell_area_m2.value()));
            enc.put_u64(canon_bits(c.mode_log_intensity.value()));
            enc.put_u64(canon_bits(c.expected_undiscovered_count.value()));
            enc.put_u64(canon_bits(c.prior_presence_prob.value()));
            enc.put_u64(canon_bits(c.laplace_log_intensity_var.value()));
            enc.put_u8(c.absence_class.tag());
            enc.put_u64(canon_bits(c.manski_pi_lo.value()));
            enc.put_u64(canon_bits(c.manski_pi_hi.value()));
            enc.put_u64(c.observed_deposits);
        }
        enc.put_u64(self.off_diagonal_covariances.len() as u64);
        for cov in &self.off_diagonal_covariances {
            enc.put_u64(cov.cell_a as u64);
            enc.put_u64(cov.cell_b as u64);
            enc.put_u64(canon_bits(cov.cov_log_intensity.value()));
        }
        blake3_hash(&enc.finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_cell(
        id: &str,
        idx: usize,
        prob: f64,
        var: f64,
        abs: AbsenceCode,
    ) -> TargetPosteriorCell {
        let (pi_lo, pi_hi) = match abs {
            AbsenceCode::A0NotLooked | AbsenceCode::A1LookedInsensitive => (0.0, 0.0),
            AbsenceCode::A2LookedSensitiveNothing => (0.35, 0.35),
            AbsenceCode::A3FoundSubEconomic => (0.60, 0.60),
            AbsenceCode::A4EffortSuspectedUnrecorded => (0.10, 0.55),
        };
        TargetPosteriorCell {
            target_id: id.to_string(),
            cell_index: idx,
            x_m: Qty::new(500_000.0 + (idx as f64) * 500.0),
            y_m: Qty::new(4_500_000.0),
            cell_area_m2: Qty::new(250_000.0),
            mode_log_intensity: Qty::new(-12.5),
            expected_undiscovered_count: Qty::new(-det::ln(1.0 - prob)),
            prior_presence_prob: Qty::new(prob),
            laplace_log_intensity_var: Qty::new(var),
            absence_class: abs,
            manski_pi_lo: Qty::new(pi_lo),
            manski_pi_hi: Qty::new(pi_hi),
            observed_deposits: u64::from(abs == AbsenceCode::A3FoundSubEconomic),
        }
    }

    #[test]
    fn spatial_intensity_grid_validates_and_digests_deterministically() {
        let grid = SpatialIntensityGrid {
            grid_id: "CARLIN-NORTH-K1".to_string(),
            crs: CrsId::NGM_UTM11N,
            search_mode: SearchMode::CoxRegional,
            digitized_effort_fraction: Qty::new(0.85),
            source_certificate_digest: blake3_hash(b"test-lpce"),
            evidence_class: EvidenceClass::ModelledUncalibrated,
            cells: vec![
                sample_cell("T0", 0, 0.30, 0.64, AbsenceCode::A0NotLooked),
                sample_cell("T1", 1, 0.25, 0.36, AbsenceCode::A2LookedSensitiveNothing),
                sample_cell(
                    "T2",
                    2,
                    0.40,
                    0.25,
                    AbsenceCode::A4EffortSuspectedUnrecorded,
                ),
            ],
            off_diagonal_covariances: vec![CovarianceEntry {
                cell_a: 0,
                cell_b: 1,
                cov_log_intensity: Qty::new(0.18),
            }],
        };
        grid.validate().expect("valid CoxRegional grid");
        assert_eq!(grid.canonical_digest(), grid.canonical_digest());
        assert_eq!(grid.covariance_between(0, 1), Some(Qty::new(0.18)));
        assert_eq!(grid.covariance_between(1, 0), Some(Qty::new(0.18)));
        assert_eq!(grid.covariance_between(0, 0), Some(Qty::new(0.64)));

        // All five AbsenceCode knowledge-state mappings match plan §11.3.
        assert_eq!(
            AbsenceCode::A0NotLooked.knowledge_state(),
            KnowledgeState::NotObservable
        );
        assert_eq!(
            AbsenceCode::A1LookedInsensitive.knowledge_state(),
            KnowledgeState::NotObservable
        );
        assert_eq!(
            AbsenceCode::A2LookedSensitiveNothing.knowledge_state(),
            KnowledgeState::Estimated
        );
        assert_eq!(
            AbsenceCode::A3FoundSubEconomic.knowledge_state(),
            KnowledgeState::Known
        );
        assert_eq!(
            AbsenceCode::A4EffortSuspectedUnrecorded.knowledge_state(),
            KnowledgeState::Unknown
        );
    }

    #[test]
    fn spatial_intensity_grid_refuses_crs_simplex_and_cauchy_schwarz_violations() {
        let mut bad_crs = SpatialIntensityGrid {
            grid_id: "BAD-CRS".to_string(),
            crs: CrsId::Epsg4326,
            search_mode: SearchMode::CoxRegional,
            digitized_effort_fraction: Qty::new(1.0),
            source_certificate_digest: blake3_hash(b"seed"),
            evidence_class: EvidenceClass::ModelledUncalibrated,
            cells: vec![sample_cell("T0", 0, 0.3, 0.5, AbsenceCode::A0NotLooked)],
            off_diagonal_covariances: Vec::new(),
        };
        assert_eq!(
            bad_crs.validate().unwrap_err().code,
            RefusalCode::CrsUnregisteredOrIncompatible106.as_str()
        );

        bad_crs.crs = CrsId::NGM_UTM11N;
        bad_crs.search_mode = SearchMode::SingleTarget;
        bad_crs.cells.push(sample_cell(
            "T1",
            1,
            0.8,
            0.5,
            AbsenceCode::A1LookedInsensitive,
        ));
        assert_eq!(
            bad_crs.validate().unwrap_err().code,
            RefusalCode::OutsidePhysicalDomain109.as_str()
        );

        // Cauchy-Schwarz violation: sqrt(0.5 * 0.5) = 0.5, cov = 0.75 -> refused.
        bad_crs.search_mode = SearchMode::CoxRegional;
        bad_crs.off_diagonal_covariances.push(CovarianceEntry {
            cell_a: 0,
            cell_b: 1,
            cov_log_intensity: Qty::new(0.75),
        });
        assert_eq!(
            bad_crs.validate().unwrap_err().code,
            RefusalCode::OutsidePhysicalDomain109.as_str()
        );

        // INV-006: model posterior grid cannot claim EvidenceClass::Measured; evidence_class also
        // contributes to SPGR canonical digest.
        bad_crs.off_diagonal_covariances.clear();
        let d_uncal = bad_crs.canonical_digest();
        bad_crs.evidence_class = EvidenceClass::ModelledCalibrated;
        let d_cal = bad_crs.canonical_digest();
        assert_ne!(d_uncal, d_cal, "SPGR digest must commit to evidence_class");
        bad_crs.evidence_class = EvidenceClass::Measured;
        assert_eq!(
            bad_crs.validate().unwrap_err().code,
            RefusalCode::OutsidePhysicalDomain109.as_str()
        );
    }
}
