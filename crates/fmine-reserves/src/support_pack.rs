//! Determinism: BitwisePortable
//!
//! Hallmark QP classification support pack without class labels (`BD-223`, `G-HALL-1`, `G-HALL-5`,
//! `G-HALL-6`, `INV-002`, plan §24.4, §24.10 GB-33).
//!
//! ## Hard Non-Classification Rule (`G-HALL-1`)
//! The pack supplies volume-by-metric evidence **for** the Competent/Qualified Person's decision:
//! kriging efficiency (`KE`), slope of regression (`SOR`), drill spacing vs variogram range,
//! distance-to-data and extrapolation flags, simulation-based production-volume tolerance
//! probabilities across variogram particles (GB-33), interpretation-hypothesis metal shares (`L1`),
//! analogous mined-domain reconciliation history (`Touchstone`), data-verification index digest
//! (`BD-174`), and `G-HALL-6` tenure flags (`BD-294`).
//!
//! **What the pack NEVER does:** emit a class label (`Measured`, `Indicated`, `Inferred`, `Proved`,
//! `Proven`, `Probable`), a "suggested class", or a thresholded class map. Any attempt to smuggle
//! class labels into volume/working tags or threshold metrics into class names is refused with
//! [`ReservesError::ClassifierForbidden`] (`G-HALL-1`).

use std::collections::BTreeSet;

use fmine_core::codec::Encoder;
use fmine_core::hash::{Digest32, blake3_hash};

use crate::ownership::{TenureAssessment, TenureFlag};
use crate::register::{DateYmd, ExactRatio, MAX_ITEMS, check_id, check_text, put_date, put_ratio};
use crate::{RESERVE_DISCLOSURE_CLAIM, ReservesError};

/// Inner frame tag for canonical [`RenderedSupportPack`] digest (`FMNE` `CSPK` v1).
pub const SUPPORT_PACK_TAG: [u8; 4] = *b"CSPK";
/// Frame version for `CSPK`.
pub const SUPPORT_PACK_VERSION: u16 = 1;

/// Mandatory heuristic caveat 1 (plan §24.4, E388).
pub const CAVEAT_MARGIN_SENSITIVITY: &str = "INDUSTRY HEURISTIC (NOT A CLASSIFICATION RULE): +/-15% tolerance can be too loose because operating margins rarely exceed 15% (E388).";
/// Mandatory heuristic caveat 2 (plan §24.4, E159).
pub const CAVEAT_PRODUCTION_VOLUME_STATIONARITY: &str = "Production-volume choice is a declared parameter; simulation probabilities are highly sensitive to production volume and assume stationarity (E159).";

/// Production-period horizon for a simulation-based heuristic tolerance triple (plan §24.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProductionPeriod {
    Monthly,
    Quarterly,
    Annual,
}

impl ProductionPeriod {
    const fn tag(self) -> u8 {
        match self {
            Self::Monthly => 1,
            Self::Quarterly => 2,
            Self::Annual => 3,
        }
    }

    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Monthly => "monthly",
            Self::Quarterly => "quarterly",
            Self::Annual => "annual",
        }
    }
}

/// Registered simulation heuristic policy triple `(period, ±tolerance, confidence)` (plan §24.4,
/// E263, E387). Named purely by horizon, tolerance, and confidence — NEVER by a class name (`G-HALL-1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HeuristicPolicyTriple {
    pub period: ProductionPeriod,
    /// Relative metal tolerance fraction in `(0, 1]` (e.g., `15/100` for ±15%).
    pub tolerance_frac: ExactRatio,
    /// Nominal confidence fraction in `(0, 1)` (e.g., `9/10` for 90%).
    pub confidence_frac: ExactRatio,
}

impl HeuristicPolicyTriple {
    /// Validated constructor ensuring exact rational fractions `tolerance ∈ (0, 1]`, `confidence ∈ (0, 1)`.
    pub fn new(
        period: ProductionPeriod,
        tolerance_frac: ExactRatio,
        confidence_frac: ExactRatio,
    ) -> Result<Self, ReservesError> {
        let t = Self {
            period,
            tolerance_frac,
            confidence_frac,
        };
        t.validate()?;
        Ok(t)
    }

    /// Standard quarterly ±15% at 90% heuristic policy triple (E263, E387).
    pub fn standard_quarterly_15_90() -> Result<Self, ReservesError> {
        Self::new(
            ProductionPeriod::Quarterly,
            ExactRatio::new(15, 100)?,
            ExactRatio::new(90, 100)?,
        )
    }

    /// Standard annual ±15% at 90% heuristic policy triple (E263, E387).
    pub fn standard_annual_15_90() -> Result<Self, ReservesError> {
        Self::new(
            ProductionPeriod::Annual,
            ExactRatio::new(15, 100)?,
            ExactRatio::new(90, 100)?,
        )
    }

    /// Tighter annual ±10% at 95% heuristic policy triple (E387).
    pub fn standard_annual_10_95() -> Result<Self, ReservesError> {
        Self::new(
            ProductionPeriod::Annual,
            ExactRatio::new(10, 100)?,
            ExactRatio::new(95, 100)?,
        )
    }

    /// Wide annual ±30% at 90% heuristic policy triple (E263).
    pub fn standard_annual_30_90() -> Result<Self, ReservesError> {
        Self::new(
            ProductionPeriod::Annual,
            ExactRatio::new(30, 100)?,
            ExactRatio::new(90, 100)?,
        )
    }

    pub fn validate(&self) -> Result<(), ReservesError> {
        if !self.tolerance_frac.is_positive() || self.tolerance_frac > ExactRatio::one() {
            return Err(ReservesError::invalid(
                "heuristic.tolerance_frac",
                format!(
                    "tolerance_frac must lie in (0, 1], got {}",
                    self.tolerance_frac
                ),
            ));
        }
        if !self.confidence_frac.is_positive() || self.confidence_frac >= ExactRatio::one() {
            return Err(ReservesError::invalid(
                "heuristic.confidence_frac",
                format!(
                    "confidence_frac must lie in (0, 1), got {}",
                    self.confidence_frac
                ),
            ));
        }
        Ok(())
    }
}

/// One variogram-particle sensitivity point for `P(metal within ±t over period)` (GB-33, plan §24.10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariogramParticleProb {
    pub particle_id: String,
    /// Declared average inter-SMU error correlation `ρ̄` in `[0, 1]`.
    pub mean_smu_correlation: ExactRatio,
    /// Resulting probability `P(within ±t)` in `[0, 1]`.
    pub probability_within_tol: ExactRatio,
}

impl VariogramParticleProb {
    pub fn validate(&self) -> Result<(), ReservesError> {
        check_id("particle.particle_id", &self.particle_id)?;
        check_no_class_label_smuggling("particle.particle_id", &self.particle_id)?;
        if self.mean_smu_correlation.is_negative() || self.mean_smu_correlation > ExactRatio::one()
        {
            return Err(ReservesError::invalid(
                "particle.mean_smu_correlation",
                format!(
                    "mean_smu_correlation must lie in [0, 1], got {}",
                    self.mean_smu_correlation
                ),
            ));
        }
        if self.probability_within_tol.is_negative()
            || self.probability_within_tol > ExactRatio::one()
        {
            return Err(ReservesError::invalid(
                "particle.probability_within_tol",
                format!(
                    "probability_within_tol must lie in [0, 1], got {}",
                    self.probability_within_tol
                ),
            ));
        }
        Ok(())
    }
}

/// Simulation heuristic result for one volume under one declared [`HeuristicPolicyTriple`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimulationHeuristicCheck {
    pub policy: HeuristicPolicyTriple,
    /// Declared production-volume tonnes basis (E159: results are highly sensitive to this choice).
    pub production_volume_tonnes: ExactRatio,
    /// Posterior probability across the declared variogram ensemble (`[0, 1]`).
    pub ensemble_probability: ExactRatio,
    /// Per-variogram-particle sensitivity breakdown (GB-33: shows crossing around confidence threshold).
    pub particle_sensitivity: Vec<VariogramParticleProb>,
}

impl SimulationHeuristicCheck {
    pub fn validate(&self) -> Result<(), ReservesError> {
        self.policy.validate()?;
        if !self.production_volume_tonnes.is_positive() {
            return Err(ReservesError::invalid(
                "simulation.production_volume_tonnes",
                "production_volume_tonnes must be strictly positive",
            ));
        }
        if self.ensemble_probability.is_negative() || self.ensemble_probability > ExactRatio::one()
        {
            return Err(ReservesError::invalid(
                "simulation.ensemble_probability",
                format!(
                    "ensemble_probability must lie in [0, 1], got {}",
                    self.ensemble_probability
                ),
            ));
        }
        if self.particle_sensitivity.is_empty() || self.particle_sensitivity.len() > MAX_ITEMS {
            return Err(ReservesError::invalid(
                "simulation.particle_sensitivity",
                "at least one variogram particle sensitivity point is required (GB-33)",
            ));
        }
        let mut seen = BTreeSet::new();
        for p in &self.particle_sensitivity {
            p.validate()?;
            if !seen.insert(p.particle_id.as_str()) {
                return Err(ReservesError::invalid(
                    "simulation.particle_sensitivity",
                    format!("duplicate particle_id '{}'", p.particle_id),
                ));
            }
        }
        Ok(())
    }
}

/// One L1 geological interpretation-hypothesis weight and metal-share dependence (plan §24.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HypothesisMetalShare {
    pub hypothesis_id: String,
    /// Posterior hypothesis probability weight in `[0, 1]` (must sum to `1` across hypotheses).
    pub posterior_weight: ExactRatio,
    /// Fraction of the volume's metal that depends on this interpretation (`[0, 1]`).
    pub metal_share_if_true: ExactRatio,
}

impl HypothesisMetalShare {
    pub fn validate(&self) -> Result<(), ReservesError> {
        check_id("hypothesis.hypothesis_id", &self.hypothesis_id)?;
        check_no_class_label_smuggling("hypothesis.hypothesis_id", &self.hypothesis_id)?;
        if self.posterior_weight.is_negative() || self.posterior_weight > ExactRatio::one() {
            return Err(ReservesError::invalid(
                "hypothesis.posterior_weight",
                "posterior_weight must lie in [0, 1]",
            ));
        }
        if self.metal_share_if_true.is_negative() || self.metal_share_if_true > ExactRatio::one() {
            return Err(ReservesError::invalid(
                "hypothesis.metal_share_if_true",
                "metal_share_if_true must lie in [0, 1]",
            ));
        }
        Ok(())
    }
}

/// Analogous mined-domain reconciliation track record supplied from Touchstone (§20, §24.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainReconciliationSummary {
    pub analogous_domain_id: String,
    pub period_label: String,
    pub tonnage_factor: ExactRatio,
    pub grade_factor: ExactRatio,
    pub metal_factor: ExactRatio,
}

impl DomainReconciliationSummary {
    pub fn validate(&self) -> Result<(), ReservesError> {
        check_id("recon.analogous_domain_id", &self.analogous_domain_id)?;
        check_text("recon.period_label", &self.period_label)?;
        check_no_class_label_smuggling("recon.analogous_domain_id", &self.analogous_domain_id)?;
        check_no_class_label_smuggling("recon.period_label", &self.period_label)?;
        for (name, v) in [
            ("tonnage_factor", self.tonnage_factor),
            ("grade_factor", self.grade_factor),
            ("metal_factor", self.metal_factor),
        ] {
            if !v.is_positive() {
                return Err(ReservesError::invalid(
                    name,
                    format!("reconciliation factor must be strictly positive, got {v}"),
                ));
            }
        }
        Ok(())
    }
}

/// Volume-by-metric evidence bundle for one geological domain/volume (NEVER carries a class label!).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainSupportMetrics {
    pub volume_id: String,
    pub domain_id: String,
    /// Kriging efficiency `KE <= 1`.
    pub kriging_efficiency: ExactRatio,
    /// Slope of regression `SOR`.
    pub slope_of_regression: ExactRatio,
    /// Nominal drill spacing (metres, `> 0`).
    pub drill_spacing_m: ExactRatio,
    /// Primary variogram range (metres, `> 0`).
    pub variogram_range_m: ExactRatio,
    /// Distance to nearest informing composite (metres, `>= 0`).
    pub distance_to_data_m: ExactRatio,
    /// Explicit flag when the volume sits outside the informing drillhull.
    pub extrapolated: bool,
    /// Optional internal non-CIM working tag (e.g. Pueblo Viejo `"Inventory"`, §24.4);
    /// NEVER allowed on public renders (`G-HALL-5`) and NEVER a CIM/JORC class name (`G-HALL-1`).
    pub internal_working_tag: Option<String>,
    /// Simulation heuristic checks across declared policy triples (with variogram sensitivity).
    pub simulation_checks: Vec<SimulationHeuristicCheck>,
    /// L1 geological interpretation-hypothesis weights (must conserve to `1` when non-empty).
    pub hypothesis_shares: Vec<HypothesisMetalShare>,
    /// Analogous mined-domain Touchstone reconciliation track record.
    pub reconciliation_record: Vec<DomainReconciliationSummary>,
}

impl DomainSupportMetrics {
    /// Exact ratio `drill_spacing_m / variogram_range_m`.
    pub fn spacing_to_range_ratio(&self) -> Result<ExactRatio, ReservesError> {
        self.drill_spacing_m.checked_div(self.variogram_range_m)
    }

    pub fn validate(&self) -> Result<(), ReservesError> {
        check_id("volume.volume_id", &self.volume_id)?;
        check_id("volume.domain_id", &self.domain_id)?;
        check_no_class_label_smuggling("volume.volume_id", &self.volume_id)?;
        check_no_class_label_smuggling("volume.domain_id", &self.domain_id)?;
        if self.kriging_efficiency > ExactRatio::one() {
            return Err(ReservesError::invalid(
                "volume.kriging_efficiency",
                format!("KE cannot exceed 1, got {}", self.kriging_efficiency),
            ));
        }
        if !self.drill_spacing_m.is_positive() {
            return Err(ReservesError::invalid(
                "volume.drill_spacing_m",
                "drill_spacing_m must be strictly positive",
            ));
        }
        if !self.variogram_range_m.is_positive() {
            return Err(ReservesError::invalid(
                "volume.variogram_range_m",
                "variogram_range_m must be strictly positive",
            ));
        }
        if self.distance_to_data_m.is_negative() {
            return Err(ReservesError::invalid(
                "volume.distance_to_data_m",
                "distance_to_data_m must be non-negative",
            ));
        }
        if let Some(tag) = &self.internal_working_tag {
            check_text("volume.internal_working_tag", tag)?;
            check_no_class_label_smuggling("volume.internal_working_tag", tag)?;
        }
        if self.simulation_checks.is_empty() || self.simulation_checks.len() > MAX_ITEMS {
            return Err(ReservesError::invalid(
                "volume.simulation_checks",
                "at least one SimulationHeuristicCheck is required",
            ));
        }
        for chk in &self.simulation_checks {
            chk.validate()?;
        }
        if !self.hypothesis_shares.is_empty() {
            if self.hypothesis_shares.len() > MAX_ITEMS {
                return Err(ReservesError::invalid(
                    "volume.hypothesis_shares",
                    "hypothesis_shares count overflow",
                ));
            }
            let mut w_sum = ExactRatio::zero();
            let mut seen_h = BTreeSet::new();
            for h in &self.hypothesis_shares {
                h.validate()?;
                if !seen_h.insert(h.hypothesis_id.as_str()) {
                    return Err(ReservesError::invalid(
                        "volume.hypothesis_shares",
                        format!("duplicate hypothesis_id '{}'", h.hypothesis_id),
                    ));
                }
                w_sum = w_sum.checked_add(h.posterior_weight)?;
            }
            if w_sum != ExactRatio::one() {
                return Err(ReservesError::Conservation {
                    detail: format!(
                        "volume '{}' hypothesis posterior weights sum to {w_sum}, expected 1",
                        self.volume_id
                    ),
                });
            }
        }
        for rec in &self.reconciliation_record {
            rec.validate()?;
        }
        Ok(())
    }
}

/// Output lane for support-pack rendering (`G-HALL-5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SupportPackLane {
    /// Internal QP review briefing (allows non-CIM internal working tags such as `"Inventory"`).
    InternalQp,
    /// Publicly inspectable methodology summary (refuses internal working tags with `FMINE-REF-301`).
    PublicMethodology,
}

/// Input bundle assembled for the Competent/Qualified Person (`BD-223`, plan §24.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassificationSupportPack {
    pub pack_id: String,
    pub deposit_id: String,
    pub as_of_date: DateYmd,
    /// Reference to the `BD-174` / §24.5 QP data-verification evidence index.
    pub data_verification_ref: String,
    pub data_verification_digest: Digest32,
    pub volumes: Vec<DomainSupportMetrics>,
    /// `G-HALL-6` tenure flags attached to the QP pack (from `ownership::evaluate_tenure_g_hall_6`).
    pub tenure_flags: Vec<TenureFlag>,
}

/// Rendered deterministic QP support pack with canonical `CSPK` v1 BLAKE3 digest (`BD-223`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedSupportPack {
    pub pack_id: String,
    pub deposit_id: String,
    pub as_of_date: DateYmd,
    pub lane: SupportPackLane,
    pub caveats: Vec<String>,
    pub text: String,
    pub digest: Digest32,
}

impl RenderedSupportPack {
    /// Hard-wired `false` (`G-HALL-1`): a support pack NEVER emits class labels or suggested classes.
    #[must_use]
    pub const fn emits_class_labels(&self) -> bool {
        false
    }

    /// Hard-wired `false` (`INV-002`).
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        RESERVE_DISCLOSURE_CLAIM
    }
}

impl ClassificationSupportPack {
    /// Attaches flags matching `self.deposit_id` from a [`TenureAssessment`] (`G-HALL-6`, `BD-294`)
    /// directly into this QP pack (ignoring unrelated deposits from a multi-site assessment).
    pub fn with_tenure_assessment(mut self, assessment: &TenureAssessment) -> Self {
        self.tenure_flags = assessment
            .flags
            .iter()
            .filter(|f| f.deposit_id == self.deposit_id)
            .cloned()
            .collect();
        self
    }

    pub fn validate(&self) -> Result<(), ReservesError> {
        check_id("support_pack.pack_id", &self.pack_id)?;
        check_id("support_pack.deposit_id", &self.deposit_id)?;
        check_no_class_label_smuggling("support_pack.pack_id", &self.pack_id)?;
        check_no_class_label_smuggling("support_pack.deposit_id", &self.deposit_id)?;
        self.as_of_date.validate()?;
        check_id(
            "support_pack.data_verification_ref",
            &self.data_verification_ref,
        )?;
        check_no_class_label_smuggling(
            "support_pack.data_verification_ref",
            &self.data_verification_ref,
        )?;
        if self.data_verification_digest.0 == [0u8; 32] {
            return Err(ReservesError::invalid(
                "support_pack.data_verification_digest",
                "data_verification_digest cannot be all-zero",
            ));
        }
        if self.volumes.is_empty() || self.volumes.len() > MAX_ITEMS {
            return Err(ReservesError::invalid(
                "support_pack.volumes",
                "support pack requires at least one DomainSupportMetrics volume",
            ));
        }
        let mut seen = BTreeSet::new();
        for v in &self.volumes {
            v.validate()?;
            if !seen.insert(v.volume_id.as_str()) {
                return Err(ReservesError::invalid(
                    "support_pack.volumes",
                    format!("duplicate volume_id '{}'", v.volume_id),
                ));
            }
        }
        for flag in &self.tenure_flags {
            if flag.deposit_id != self.deposit_id {
                return Err(ReservesError::BasisMismatch {
                    detail: format!(
                        "tenure flag '{}' targets deposit '{}', not support pack deposit '{}'",
                        flag.instrument_id, flag.deposit_id, self.deposit_id
                    ),
                });
            }
            check_no_class_label_smuggling("tenure_flag.instrument_id", &flag.instrument_id)?;
            check_no_class_label_smuggling("tenure_flag.detail", &flag.detail)?;
        }
        Ok(())
    }

    /// Renders a deterministic volume-by-metric QP briefing (NEVER emits class labels, `G-HALL-1`).
    /// Refuses internal non-CIM working tags (such as `"Inventory"`) on `SupportPackLane::PublicMethodology`
    /// with `FMINE-REF-301` (`G-HALL-5`).
    pub fn render(&self, lane: SupportPackLane) -> Result<RenderedSupportPack, ReservesError> {
        self.validate()?;
        if lane == SupportPackLane::PublicMethodology {
            for v in &self.volumes {
                if let Some(tag) = &v.internal_working_tag {
                    return Err(ReservesError::MnpiWall {
                        detail: format!(
                            "volume '{}' carries internal non-CIM working tag '{tag}' refused on public support-pack lane (G-HALL-5)",
                            v.volume_id
                        ),
                    });
                }
            }
        }

        let mut sorted_volumes: Vec<&DomainSupportMetrics> = self.volumes.iter().collect();
        sorted_volumes.sort_by(|a, b| a.volume_id.cmp(&b.volume_id));

        let caveats = vec![
            CAVEAT_MARGIN_SENSITIVITY.to_string(),
            CAVEAT_PRODUCTION_VOLUME_STATIONARITY.to_string(),
        ];

        let mut lines = Vec::new();
        lines.push(format!(
            "HALLMARK CLASSIFICATION SUPPORT PACK {} (NO CLASS LABELS — G-HALL-1)",
            self.pack_id
        ));
        lines.push(format!(
            "Deposit: {} | As-Of: {} | Data-Verification Index: {}",
            self.deposit_id, self.as_of_date, self.data_verification_ref
        ));
        for c in &caveats {
            lines.push(format!("CAVEAT: {c}"));
        }
        for v in &sorted_volumes {
            let ratio = v.spacing_to_range_ratio()?;
            let tag_note = match &v.internal_working_tag {
                Some(t) => format!(" | internal_tag={t}"),
                None => String::new(),
            };
            lines.push(format!(
                "VOLUME {} (domain={}): KE={}, SOR={}, spacing={}m, range={}m, spacing/range={}, dist_to_data={}m, extrapolated={}{}",
                v.volume_id,
                v.domain_id,
                v.kriging_efficiency,
                v.slope_of_regression,
                v.drill_spacing_m,
                v.variogram_range_m,
                ratio,
                v.distance_to_data_m,
                v.extrapolated,
                tag_note
            ));
            let mut sorted_checks: Vec<&SimulationHeuristicCheck> =
                v.simulation_checks.iter().collect();
            sorted_checks.sort_by(|a, b| {
                a.policy
                    .period
                    .cmp(&b.policy.period)
                    .then_with(|| a.policy.tolerance_frac.cmp(&b.policy.tolerance_frac))
                    .then_with(|| a.policy.confidence_frac.cmp(&b.policy.confidence_frac))
                    .then_with(|| a.production_volume_tonnes.cmp(&b.production_volume_tonnes))
            });
            for chk in sorted_checks {
                lines.push(format!(
                    "  HEURISTIC {} +/-{} @ {}: prod_vol={}t, P_ensemble={}",
                    chk.policy.period.code(),
                    chk.policy.tolerance_frac,
                    chk.policy.confidence_frac,
                    chk.production_volume_tonnes,
                    chk.ensemble_probability
                ));
                let mut sorted_particles: Vec<&VariogramParticleProb> =
                    chk.particle_sensitivity.iter().collect();
                sorted_particles.sort_by(|a, b| a.particle_id.cmp(&b.particle_id));
                for p in sorted_particles {
                    lines.push(format!(
                        "    particle {} (rho_bar={}): P={}",
                        p.particle_id, p.mean_smu_correlation, p.probability_within_tol
                    ));
                }
            }
            let mut sorted_hyps: Vec<&HypothesisMetalShare> = v.hypothesis_shares.iter().collect();
            sorted_hyps.sort_by(|a, b| a.hypothesis_id.cmp(&b.hypothesis_id));
            for h in sorted_hyps {
                lines.push(format!(
                    "  HYPOTHESIS {}: weight={}, metal_share={}",
                    h.hypothesis_id, h.posterior_weight, h.metal_share_if_true
                ));
            }
            let mut sorted_recons: Vec<&DomainReconciliationSummary> =
                v.reconciliation_record.iter().collect();
            sorted_recons.sort_by(|a, b| {
                a.analogous_domain_id
                    .cmp(&b.analogous_domain_id)
                    .then_with(|| a.period_label.cmp(&b.period_label))
            });
            for rec in sorted_recons {
                lines.push(format!(
                    "  RECONCILIATION {} ({}): tonnes={}, grade={}, metal={}",
                    rec.analogous_domain_id,
                    rec.period_label,
                    rec.tonnage_factor,
                    rec.grade_factor,
                    rec.metal_factor
                ));
            }
        }
        let mut sorted_flags: Vec<&TenureFlag> = self.tenure_flags.iter().collect();
        sorted_flags.sort_by(|a, b| {
            a.deposit_id
                .cmp(&b.deposit_id)
                .then_with(|| a.instrument_id.cmp(&b.instrument_id))
                .then_with(|| a.detail.cmp(&b.detail))
        });
        for f in sorted_flags {
            lines.push(format!(
                "TENURE_FLAG [{}] {}: {}",
                f.deposit_id, f.instrument_id, f.detail
            ));
        }

        let text = lines.join("\n");
        // Final belt-and-suspenders G-HALL-1 post-condition check over the rendered output!
        check_no_class_label_smuggling("rendered_support_pack.text", &text)?;

        let mut enc = Encoder::new_frame(SUPPORT_PACK_TAG, SUPPORT_PACK_VERSION);
        enc.put_str(&self.pack_id);
        enc.put_str(&self.deposit_id);
        put_date(&mut enc, self.as_of_date);
        enc.put_u8(match lane {
            SupportPackLane::InternalQp => 1,
            SupportPackLane::PublicMethodology => 2,
        });
        enc.put_str(&self.data_verification_ref);
        enc.put_fixed(&self.data_verification_digest.0);
        enc.put_u32(sorted_volumes.len() as u32);
        for v in &sorted_volumes {
            enc.put_str(&v.volume_id);
            enc.put_str(&v.domain_id);
            put_ratio(&mut enc, v.kriging_efficiency);
            put_ratio(&mut enc, v.slope_of_regression);
            put_ratio(&mut enc, v.drill_spacing_m);
            put_ratio(&mut enc, v.variogram_range_m);
            put_ratio(&mut enc, v.distance_to_data_m);
            enc.put_u8(u8::from(v.extrapolated));
            enc.put_str(v.internal_working_tag.as_deref().unwrap_or(""));
            let mut sorted_checks: Vec<&SimulationHeuristicCheck> =
                v.simulation_checks.iter().collect();
            sorted_checks.sort_by(|a, b| {
                a.policy
                    .period
                    .cmp(&b.policy.period)
                    .then_with(|| a.policy.tolerance_frac.cmp(&b.policy.tolerance_frac))
                    .then_with(|| a.policy.confidence_frac.cmp(&b.policy.confidence_frac))
                    .then_with(|| a.production_volume_tonnes.cmp(&b.production_volume_tonnes))
            });
            enc.put_u32(sorted_checks.len() as u32);
            for chk in sorted_checks {
                enc.put_u8(chk.policy.period.tag());
                put_ratio(&mut enc, chk.policy.tolerance_frac);
                put_ratio(&mut enc, chk.policy.confidence_frac);
                put_ratio(&mut enc, chk.production_volume_tonnes);
                put_ratio(&mut enc, chk.ensemble_probability);
            }
        }
        enc.put_str(&text);
        enc.put_u8(0); // emits_class_labels == false
        enc.put_u8(u8::from(RESERVE_DISCLOSURE_CLAIM));
        let digest = blake3_hash(&enc.finish());

        Ok(RenderedSupportPack {
            pack_id: self.pack_id.clone(),
            deposit_id: self.deposit_id.clone(),
            as_of_date: self.as_of_date,
            lane,
            caveats,
            text,
            digest,
        })
    }
}

/// Explicit `G-HALL-1` refusal for any attempt to threshold support-pack metrics (KE, SOR, drill
/// spacing, or simulation probability) into CIM/JORC/S-K 1300 class names or colour-coded class maps.
#[must_use]
pub fn refuse_metric_threshold_classification(metric_rule: &str) -> ReservesError {
    ReservesError::ClassifierForbidden {
        detail: format!(
            "G-HALL-1: thresholding support-pack metrics into class labels ({metric_rule}) is forbidden; a volume-by-metric view is permitted, classification requires a signed human CompetentPersonAct"
        ),
    }
}

/// Guards against smuggling CIM/JORC/S-K 1300 class names or suggested-class language into
/// support-pack identifiers, working tags, or rendered text (`G-HALL-1`).
pub(crate) fn check_no_class_label_smuggling(field: &str, text: &str) -> Result<(), ReservesError> {
    let lower = text.to_ascii_lowercase();
    for phrase in [
        "suggested class",
        "suggested_class",
        "class map",
        "class_map",
        "colour-coded class",
        "color-coded class",
    ] {
        if lower.contains(phrase) {
            return Err(ReservesError::ClassifierForbidden {
                detail: format!(
                    "G-HALL-1: '{field}' contains forbidden classification phrasing '{phrase}'"
                ),
            });
        }
    }
    for token in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
        if matches!(
            token,
            "measured" | "indicated" | "inferred" | "proved" | "proven" | "probable"
        ) {
            return Err(ReservesError::ClassifierForbidden {
                detail: format!(
                    "G-HALL-1: '{field}' contains forbidden resource/reserve class token '{token}'"
                ),
            });
        }
    }
    Ok(())
}
