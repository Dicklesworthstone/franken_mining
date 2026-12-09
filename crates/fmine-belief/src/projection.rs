//! Determinism: BitwisePortable
//! Multi-realization `TonnageGradeCertificate` (`INV-014`, `G-STRATA-2`, `G-STRATA-3`,
//! `G-STRATA-6`) and `ClassificationSupportPack` (`G-STRATA-7`, `INV-002`) (plan §13.3, §13.11).

use std::collections::BTreeSet;

use fmine_claim::SpatialSupport;
use fmine_core::codec::Encoder;
use fmine_core::det::sqrt;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_units::{Contained, Dry, Grade, Mass, Neutral, Qty};

/// Exact statutory grams per troy ounce.
pub const GRAMS_PER_TROY_OZ: f64 = 31.103_476_8;

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

/// Belief projection staleness state (`G-STRATA-6`, plan §13.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BeliefStaleness {
    Fresh,
    Stale { since_seq: u64, cause: String },
    Superseded { replacement_hash_hex: String },
}

/// Grid-frame identifier enforced by `G-STRATA-3`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GridFrameId(pub String);

/// Single block's extensive dry mass and metal across one realization (strictly one support & frame).
#[derive(Debug, Clone, PartialEq)]
pub struct RealizationBlockSample {
    pub block_id: String,
    pub support: SpatialSupport,
    pub grid_frame: GridFrameId,
    pub dry_tonnes: Qty<Mass, Dry>,
    pub grade_gpt: Grade<Contained>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TonnageGradeInput {
    pub region_id: String,
    pub expected_support: SpatialSupport,
    pub expected_grid_frame: GridFrameId,
    pub staleness: BeliefStaleness,
    /// Realization ensemble: outer vec = realizations (`M >= 1`), inner vec = blocks in region.
    pub realizations: Vec<Vec<RealizationBlockSample>>,
    /// Cut-off grades (g/t) to report tonnage/metal/grade distributions above.
    pub cutoffs_gpt: Vec<Grade<Contained>>,
    pub calibrated: bool,
}

/// Per-cutoff ensemble distribution (`P10/P50/P90`, MC half-width; grade derived strictly as `metal / tonnes`).
#[derive(Debug, Clone, PartialEq)]
pub struct CutoffDistributionRow {
    pub cutoff_gpt: Grade<Contained>,
    pub tonnes_p10: Qty<Mass, Dry>,
    pub tonnes_p50: Qty<Mass, Dry>,
    pub tonnes_p90: Qty<Mass, Dry>,
    pub tonnes_mean: Qty<Mass, Dry>,
    pub tonnes_mc_halfwidth_95: Qty<Mass, Dry>,
    pub metal_oz_p10: Qty<Mass, Dry, Contained>,
    pub metal_oz_p50: Qty<Mass, Dry, Contained>,
    pub metal_oz_p90: Qty<Mass, Dry, Contained>,
    pub metal_oz_mean: Qty<Mass, Dry, Contained>,
    pub metal_oz_mc_halfwidth_95: Qty<Mass, Dry, Contained>,
    /// Exact derived mean grade `(metal_oz_mean * 31.1034768) / tonnes_mean` (never averaged grades!).
    pub derived_grade_gpt: Grade<Contained>,
}

/// Self-verifying `TonnageGradeCertificate` (plan §13.11; `INV-002` false disclosure flag).
#[derive(Debug, Clone, PartialEq)]
pub struct TonnageGradeCertificate {
    pub region_id: String,
    pub realization_count: usize,
    pub evidence_class: EvidenceClass,
    pub rows: Vec<CutoffDistributionRow>,
    pub digest_hex: String,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

fn percentile_sorted(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let pos = q.clamp(0.0, 1.0) * ((sorted.len() - 1) as f64);
    let lo = (pos.floor() as usize).min(sorted.len() - 1);
    let hi = (lo + 1).min(sorted.len() - 1);
    let frac = pos - (lo as f64);
    sorted[lo] * (1.0 - frac) + sorted[hi] * frac
}

fn mc_halfwidth_95(values: &[f64], mean: f64) -> f64 {
    if values.len() < 2 {
        return 0.0;
    }
    let n = values.len() as f64;
    let var: f64 = values.iter().map(|&v| (v - mean) * (v - mean)).sum::<f64>() / (n - 1.0);
    1.959_963_984_540_054 * sqrt(var / n)
}

/// Build an ensemble `TonnageGradeCertificate` enforcing `G-STRATA-2`, `G-STRATA-3`, `G-STRATA-6`,
/// and `INV-014` (`grade = metal / tonnes`).
pub fn build_tonnage_grade_certificate(
    input: &TonnageGradeInput,
) -> Result<TonnageGradeCertificate, Refusal> {
    if input.region_id.trim().is_empty()
        || input.expected_grid_frame.0.trim().is_empty()
        || input.realizations.is_empty()
        || input.cutoffs_gpt.is_empty()
    {
        return Err(domain_err(
            "fmine-belief::projection: region_id, grid_frame, realizations, and cutoffs must be non-empty",
        ));
    }
    if input.staleness != BeliefStaleness::Fresh {
        return Err(Refusal::new(
            RefusalCode::StaleAnchor502,
            format!(
                "G-STRATA-6: belief projection for '{}' is {:?} and blocked from disclosure packages",
                input.region_id, input.staleness
            ),
        ));
    }
    for &co in &input.cutoffs_gpt {
        let co_v = co.g_per_t();
        if !co_v.is_finite() || co_v < 0.0 {
            return Err(domain_err(
                "fmine-belief::projection: cutoffs_gpt must be finite and non-negative",
            ));
        }
    }
    for (r_idx, blocks) in input.realizations.iter().enumerate() {
        if blocks.is_empty() {
            return Err(domain_err(format!(
                "fmine-belief::projection: realization {r_idx} has zero blocks"
            )));
        }
        for b in blocks {
            if b.support != input.expected_support {
                return Err(Refusal::new(
                    RefusalCode::SupportMismatch102,
                    format!(
                        "G-STRATA-2: block '{}' support {:?} != expected {:?}",
                        b.block_id, b.support, input.expected_support
                    ),
                ));
            }
            if b.grid_frame != input.expected_grid_frame {
                return Err(Refusal::new(
                    RefusalCode::CrsUnregisteredOrIncompatible106,
                    format!(
                        "G-STRATA-3: block '{}' grid frame '{}' != expected '{}'",
                        b.block_id, b.grid_frame.0, input.expected_grid_frame.0
                    ),
                ));
            }
            let t = b.dry_tonnes.value();
            let g = b.grade_gpt.g_per_t();
            if !t.is_finite() || t <= 0.0 || !g.is_finite() || g < 0.0 {
                return Err(domain_err(format!(
                    "fmine-belief::projection: invalid mass/grade in block '{}'",
                    b.block_id
                )));
            }
        }
    }

    let m = input.realizations.len();
    let mut rows = Vec::with_capacity(input.cutoffs_gpt.len());
    for &co in &input.cutoffs_gpt {
        let co_v = co.g_per_t();
        let mut tonnes_vec = Vec::with_capacity(m);
        let mut oz_vec = Vec::with_capacity(m);
        for blocks in &input.realizations {
            let mut t_sum = 0.0_f64;
            let mut g_sum = 0.0_f64;
            for b in blocks {
                let t = b.dry_tonnes.value();
                let g = b.grade_gpt.g_per_t();
                if g >= co_v {
                    t_sum += t;
                    g_sum += t * g;
                }
            }
            tonnes_vec.push(t_sum);
            oz_vec.push(g_sum / GRAMS_PER_TROY_OZ);
        }
        let tonnes_mean = tonnes_vec.iter().sum::<f64>() / (m as f64);
        let metal_oz_mean = oz_vec.iter().sum::<f64>() / (m as f64);
        let tonnes_mc_halfwidth_95 = mc_halfwidth_95(&tonnes_vec, tonnes_mean);
        let metal_oz_mc_halfwidth_95 = mc_halfwidth_95(&oz_vec, metal_oz_mean);
        tonnes_vec.sort_by(f64::total_cmp);
        oz_vec.sort_by(f64::total_cmp);
        let derived_grade_gpt = if tonnes_mean > 0.0 {
            (metal_oz_mean * GRAMS_PER_TROY_OZ) / tonnes_mean
        } else {
            0.0
        };
        rows.push(CutoffDistributionRow {
            cutoff_gpt: co,
            tonnes_p10: Qty::new(percentile_sorted(&tonnes_vec, 0.10)),
            tonnes_p50: Qty::new(percentile_sorted(&tonnes_vec, 0.50)),
            tonnes_p90: Qty::new(percentile_sorted(&tonnes_vec, 0.90)),
            tonnes_mean: Qty::new(tonnes_mean),
            tonnes_mc_halfwidth_95: Qty::new(tonnes_mc_halfwidth_95),
            metal_oz_p10: Qty::new(percentile_sorted(&oz_vec, 0.10)),
            metal_oz_p50: Qty::new(percentile_sorted(&oz_vec, 0.50)),
            metal_oz_p90: Qty::new(percentile_sorted(&oz_vec, 0.90)),
            metal_oz_mean: Qty::new(metal_oz_mean),
            metal_oz_mc_halfwidth_95: Qty::new(metal_oz_mc_halfwidth_95),
            derived_grade_gpt: Grade::from_g_per_t(derived_grade_gpt),
        });
    }

    let norm = |x: f64| if x == 0.0 { 0.0 } else { x };
    let mut enc = Encoder::new_frame(*b"TGCT", 1);
    enc.put_str(&input.region_id);
    enc.put_u64(m as u64);
    for r in &rows {
        enc.put_u64(norm(r.cutoff_gpt.g_per_t()).to_bits());
        enc.put_u64(norm(r.tonnes_p50.value()).to_bits());
        enc.put_u64(norm(r.metal_oz_p50.value()).to_bits());
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(TonnageGradeCertificate {
        region_id: input.region_id.clone(),
        realization_count: m,
        evidence_class: if input.calibrated {
            EvidenceClass::ModelledCalibrated
        } else {
            EvidenceClass::ModelledUncalibrated
        },
        rows,
        digest_hex,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Per-block evidence metrics for human CP/QP classification support (`G-STRATA-7`, §13.11).
#[derive(Debug, Clone, PartialEq)]
pub struct ClassificationBlockMetric {
    pub block_id: String,
    pub kriging_efficiency: Qty<Neutral>,
    pub slope_of_regression: Qty<Neutral>,
    pub drill_spacing_over_range: Qty<Neutral>,
    /// Distance to nearest sample divided by variogram range (blocks `> max_range_multiple` are `Extrapolated`).
    pub nearest_sample_over_range: Qty<Neutral>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClassificationSupportInput {
    pub domain_id: String,
    /// Maximum `nearest_sample_over_range` multiple before `G-STRATA-7` marks a block `Extrapolated`.
    pub max_range_multiple: Qty<Neutral>,
    pub blocks: Vec<ClassificationBlockMetric>,
}

/// Evidence pack FOR the human Competent Person / QP — NEVER emits a resource class label (`INV-002`).
#[derive(Debug, Clone, PartialEq)]
pub struct ClassificationSupportPack {
    pub domain_id: String,
    pub total_blocks: usize,
    pub included_blocks: usize,
    pub extrapolated_block_ids: Vec<String>,
    pub mean_kriging_efficiency_included: Option<Qty<Neutral>>,
    pub mean_slope_of_regression_included: Option<Qty<Neutral>>,
    pub mean_spacing_over_range_included: Option<Qty<Neutral>>,
    /// Explicitly `false`: FrankenMining supplies evidence and never classifies a resource (`INV-002`).
    pub assigns_resource_class: bool,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Assemble a `ClassificationSupportPack`, tagging and excluding `G-STRATA-7` extrapolated blocks.
pub fn build_classification_support_pack(
    input: &ClassificationSupportInput,
) -> Result<ClassificationSupportPack, Refusal> {
    if input.domain_id.trim().is_empty() || input.blocks.is_empty() {
        return Err(domain_err(
            "fmine-belief::projection: domain_id and blocks must be non-empty",
        ));
    }
    let max_mult = input.max_range_multiple.value();
    if !max_mult.is_finite() || max_mult <= 0.0 {
        return Err(domain_err(
            "fmine-belief::projection: max_range_multiple must be > 0",
        ));
    }
    let mut extrapolated_block_ids = Vec::new();
    let mut seen_block_ids = BTreeSet::new();
    let mut sum_ke = 0.0_f64;
    let mut sum_sr = 0.0_f64;
    let mut sum_sp = 0.0_f64;
    let mut included = 0usize;

    for b in &input.blocks {
        if b.block_id.trim().is_empty() || !seen_block_ids.insert(b.block_id.as_str()) {
            return Err(domain_err(format!(
                "fmine-belief::projection: empty or duplicate block_id '{}'",
                b.block_id
            )));
        }
        let ke = b.kriging_efficiency.value();
        let sr = b.slope_of_regression.value();
        let sp = b.drill_spacing_over_range.value();
        let nr = b.nearest_sample_over_range.value();
        if !ke.is_finite()
            || !sr.is_finite()
            || !sp.is_finite()
            || sp < 0.0
            || !nr.is_finite()
            || nr < 0.0
        {
            return Err(domain_err(format!(
                "fmine-belief::projection: invalid metrics on block '{}'",
                b.block_id
            )));
        }
        if nr > max_mult {
            extrapolated_block_ids.push(b.block_id.clone());
        } else {
            sum_ke += ke;
            sum_sr += sr;
            sum_sp += sp;
            included += 1;
        }
    }

    let (mean_ke, mean_sr, mean_sp) = if included > 0 {
        let nf = included as f64;
        (
            Some(Qty::new(sum_ke / nf)),
            Some(Qty::new(sum_sr / nf)),
            Some(Qty::new(sum_sp / nf)),
        )
    } else {
        (None, None, None)
    };

    Ok(ClassificationSupportPack {
        domain_id: input.domain_id.clone(),
        total_blocks: input.blocks.len(),
        included_blocks: included,
        extrapolated_block_ids,
        mean_kriging_efficiency_included: mean_ke,
        mean_slope_of_regression_included: mean_sr,
        mean_spacing_over_range_included: mean_sp,
        assigns_resource_class: false,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}
