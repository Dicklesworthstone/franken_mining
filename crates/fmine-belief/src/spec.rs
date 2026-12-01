//! Determinism: BitwisePortable
//! Subsurface belief specification (`BeliefSpec`), temporal `EvidenceCut` (`INV-016`
//! `as_of_decision`), and guards `G-STRATA-1`, `G-STRATA-8`, `G-STRATA-9`, and `G-STRATA-10`
//! (plan §13.3, §13.11).

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_time::{QuadTemporalStamp, ValidTime};

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

/// 32-byte canonical BLAKE3 digest of a [`BeliefSpecInput`] (plan §13.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SpecHash(pub [u8; 32]);

/// Additivity rule of an attribute inside Strata (plan §13.3, `G-STRATA-1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BeliefAdditivity {
    Extensive,
    MassWeighted,
    VolumeWeighted,
    /// Non-additive attribute requiring an explicit registered blend rule (`G-STRATA-1`).
    NonAdditive {
        blend_rule_id: Option<String>,
    },
    Ordinal,
    Categorical,
}

/// Handling mode for below-detection assay values (`G-STRATA-10`, plan §13.11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CensoredHandling {
    /// Explicit left-censored statistical model (Tobit / interval likelihood).
    CensoredLikelihoodModel,
    /// Arbitrary constant substitution (e.g. half detection limit) — REFUSED by `G-STRATA-10`.
    ConstantSubstitution,
}

/// Immutable information cut for `as_of_decision` queries (plan §13.3, `INV-016`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceCut {
    pub record_seq: u64,
    pub valid_time: ValidTime,
    /// Maximum permissible `availability_time` (ns since epoch) for any assay entering this belief.
    pub availability_cutoff_ns: i64,
    pub qaqc_policy_hex: String,
    pub exclusion_ids: Vec<String>,
}

/// Candidate assay observation audited against an [`EvidenceCut`] (`INV-016`, `FMINE-REF-108`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssayCutCandidate {
    pub sample_id: String,
    pub stamp: QuadTemporalStamp,
}

/// Attribute declaration inside a [`BeliefSpecInput`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributeSpec {
    pub attr_id: String,
    pub unit_id: String,
    pub measurand_id: String,
    pub additivity: BeliefAdditivity,
    pub censored_handling: CensoredHandling,
}

/// Core subsurface belief specification hashed into [`SpecHash`] (plan §13.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BeliefSpecInput {
    pub domain_id: String,
    pub cut: EvidenceCut,
    pub seed_root: u64,
    pub structural_model_ref: String,
    pub attributes: Vec<AttributeSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BeliefSpecDigest {
    pub domain_id: String,
    pub spec_hash: SpecHash,
    pub digest_hex: String,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Compute canonical `SpecHash` over a validated [`BeliefSpecInput`].
pub fn hash_belief_spec(input: &BeliefSpecInput) -> Result<BeliefSpecDigest, Refusal> {
    if input.domain_id.trim().is_empty()
        || input.structural_model_ref.trim().is_empty()
        || input.cut.qaqc_policy_hex.trim().is_empty()
    {
        return Err(domain_err(
            "fmine-belief::spec: domain_id, structural_model_ref, and qaqc_policy_hex must be non-empty",
        ));
    }
    if input.attributes.is_empty() {
        return Err(domain_err(
            "fmine-belief::spec: BeliefSpec must declare at least one attribute",
        ));
    }
    for attr in &input.attributes {
        check_censored_handling(attr)?;
    }

    let mut enc = Encoder::new_frame(*b"BSFC", 1);
    enc.put_str(&input.domain_id);
    enc.put_u64(input.cut.record_seq);
    enc.put_i64(input.cut.valid_time.start_ns);
    enc.put_i64(input.cut.valid_time.end_ns);
    enc.put_i64(input.cut.availability_cutoff_ns);
    enc.put_str(&input.cut.qaqc_policy_hex);
    enc.put_u64(input.cut.exclusion_ids.len() as u64);
    for ex in &input.cut.exclusion_ids {
        enc.put_str(ex);
    }
    enc.put_u64(input.seed_root);
    enc.put_str(&input.structural_model_ref);
    enc.put_u64(input.attributes.len() as u64);
    for attr in &input.attributes {
        enc.put_str(&attr.attr_id);
        enc.put_str(&attr.unit_id);
        enc.put_str(&attr.measurand_id);
    }
    let h = blake3_hash(&enc.finish());
    let mut bytes = [0u8; 32];
    bytes.copy_from_slice(h.as_bytes());

    Ok(BeliefSpecDigest {
        domain_id: input.domain_id.clone(),
        spec_hash: SpecHash(bytes),
        digest_hex: h.to_hex(),
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// `INV-016` (`G-TIME-2`, `FMINE-REF-108`): refuse any assay whose `availability_time` exceeds
/// the `EvidenceCut` cutoff.
pub fn check_as_of_decision_assays(
    cut: &EvidenceCut,
    candidates: &[AssayCutCandidate],
) -> Result<usize, Refusal> {
    for c in candidates {
        if c.stamp.availability_time() > cut.availability_cutoff_ns {
            return Err(Refusal::new(
                RefusalCode::AssayLookahead108,
                format!(
                    "INV-016: assay '{}' availability_time ({}) exceeds EvidenceCut cutoff ({})",
                    c.sample_id,
                    c.stamp.availability_time(),
                    cut.availability_cutoff_ns
                ),
            ));
        }
    }
    Ok(candidates.len())
}

/// `G-STRATA-1` (`FMINE-REF-103`): refuse aggregating `NonAdditive`, `Ordinal`, or `Categorical`
/// attributes across supports unless a declared blend rule is supplied.
pub fn check_additivity_aggregation(attr: &AttributeSpec) -> Result<(), Refusal> {
    match &attr.additivity {
        BeliefAdditivity::Extensive
        | BeliefAdditivity::MassWeighted
        | BeliefAdditivity::VolumeWeighted => Ok(()),
        BeliefAdditivity::NonAdditive {
            blend_rule_id: Some(rule),
        } if !rule.trim().is_empty() => Ok(()),
        BeliefAdditivity::NonAdditive { .. }
        | BeliefAdditivity::Ordinal
        | BeliefAdditivity::Categorical => Err(Refusal::new(
            RefusalCode::NonAdditiveAverage103,
            format!(
                "G-STRATA-1: cannot aggregate {:?} attribute '{}' across supports without a registered blend rule",
                attr.additivity, attr.attr_id
            ),
        )),
    }
}

/// `G-STRATA-10` (`FMINE-REF-202`): refuse constant substitution for below-detection assays.
pub fn check_censored_handling(attr: &AttributeSpec) -> Result<(), Refusal> {
    if attr.censored_handling == CensoredHandling::ConstantSubstitution {
        return Err(Refusal::new(
            RefusalCode::NotObservable202,
            format!(
                "G-STRATA-10: below-detection constant substitution refused for attribute '{}'; require censored likelihood model",
                attr.attr_id
            ),
        ));
    }
    Ok(())
}

/// Particle-filter hyperparameter Effective Sample Size check (`G-STRATA-8`, `PO-STRATA-11`).
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleEssInput {
    pub domain_id: String,
    /// Unnormalized non-negative importance weights `w_i >= 0`.
    pub unnormalized_weights: Vec<f64>,
    /// Minimum ESS fraction threshold (`0.30` per `G-STRATA-8`).
    pub min_ess_fraction: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParticleEssReport {
    pub domain_id: String,
    pub particle_count: usize,
    pub ess: f64,
    pub ess_fraction: f64,
    /// True when `ESS < min_ess_fraction * N` (`G-STRATA-8` schedules a hyperparameter refit).
    pub hyper_degenerate: bool,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Evaluate self-normalized importance sampling ESS (`(sum w)^2 / sum(w^2)`) under `G-STRATA-8`.
pub fn evaluate_particle_ess(input: &ParticleEssInput) -> Result<ParticleEssReport, Refusal> {
    if input.domain_id.trim().is_empty() || input.unnormalized_weights.is_empty() {
        return Err(domain_err(
            "fmine-belief::spec: domain_id and unnormalized_weights must be non-empty",
        ));
    }
    if !input.min_ess_fraction.is_finite() || !(0.0..=1.0).contains(&input.min_ess_fraction) {
        return Err(domain_err(
            "fmine-belief::spec: min_ess_fraction must lie in [0, 1]",
        ));
    }
    let mut sum_w = 0.0_f64;
    let mut sum_w2 = 0.0_f64;
    for &w in &input.unnormalized_weights {
        if !w.is_finite() || w < 0.0 {
            return Err(domain_err(
                "fmine-belief::spec: particle weights must be finite and non-negative",
            ));
        }
        sum_w += w;
        sum_w2 += w * w;
    }
    if sum_w <= 0.0 || sum_w2 <= 0.0 {
        return Err(domain_err(
            "fmine-belief::spec: at least one particle must have strictly positive weight",
        ));
    }
    let n = input.unnormalized_weights.len();
    let ess = (sum_w * sum_w) / sum_w2;
    let ess_fraction = ess / (n as f64);
    let hyper_degenerate = ess_fraction < input.min_ess_fraction;

    Ok(ParticleEssReport {
        domain_id: input.domain_id.clone(),
        particle_count: n,
        ess,
        ess_fraction,
        hyper_degenerate,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Drill intercept contradiction against structural contact interpretation (`G-STRATA-9`).
#[derive(Debug, Clone, PartialEq)]
pub struct InterceptConflictInput {
    pub volume_id: String,
    pub hole_id: String,
    /// Predicted signed distance to contact at the observed lithology intercept (metres).
    pub predicted_contact_signed_distance_m: f64,
    /// Maximum permitted positional tolerance before flagging `Conflicted` (metres).
    pub tolerance_m: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InterceptConflictReport {
    pub volume_id: String,
    pub hole_id: String,
    pub discrepancy_m: f64,
    pub volume_conflicted: bool,
    pub requires_human_reinterpretation: bool,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Flag geological interpretation volume `Conflicted` whenever an intercept contradicts it (`G-STRATA-9`).
pub fn evaluate_intercept_conflict(
    input: &InterceptConflictInput,
) -> Result<InterceptConflictReport, Refusal> {
    if input.volume_id.trim().is_empty() || input.hole_id.trim().is_empty() {
        return Err(domain_err(
            "fmine-belief::spec: volume_id and hole_id must be non-empty",
        ));
    }
    if !input.predicted_contact_signed_distance_m.is_finite()
        || !input.tolerance_m.is_finite()
        || input.tolerance_m < 0.0
    {
        return Err(domain_err(
            "fmine-belief::spec: signed distance and non-negative tolerance must be finite",
        ));
    }
    let discrepancy_m = input.predicted_contact_signed_distance_m.abs();
    let volume_conflicted = discrepancy_m > input.tolerance_m;

    Ok(InterceptConflictReport {
        volume_id: input.volume_id.clone(),
        hole_id: input.hole_id.clone(),
        discrepancy_m,
        volume_conflicted,
        requires_human_reinterpretation: volume_conflicted,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}
