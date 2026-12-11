//! Adaptive sequential POMDP drill-target Value of Information (`ΔEVSI(x | H_t)`), closed-form
//! Gaussian-conjugate & CRN Monte Carlo EVSI, `NS-09` Cox dry-hole non-transfer updates,
//! lazy-CELF submodular optimization over pad/collar/wedge matroid constraints, and certified
//! Nemhauser–Wolsey `(1 − 1/e)` / Conforti–Cornuéjols curvature bounds (`NB-23.4`, `bd-s7mp.4`,
//! plan §11.5(D)–(E)).
//!
//! Consumes Layer-`K1` [`fmine_explore::posterior_grid::SpatialIntensityGrid`] directly (`E -> K1`,
//! zero `E -> E` coupling with `fmine-infer`). Enforces `INV-015` mandatory UU allowance
//! (`FMINE-REF-204`), `FMINE-REF-207` invalid/non-monotone thinning refusal, `L-6` zero bare `f64`,
//! and `INV-002` all-false no-claim flags.
//! Determinism: BitwisePortable

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use fmine_core::codec::Encoder;
use fmine_core::det;
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_explore::posterior_grid::{
    AbsenceCode, GridExpectedCount, SearchMode, SpatialIntensityGrid,
};
use fmine_units::Qty;

use crate::{DetectionProb, UsdMillion, ValueShare};

/// Maximum candidate holes allowed in [`solve_exact_sequential_voi_tree`] exhaustive DP oracle.
pub const MAX_EXACT_TREE_CANDIDATES: usize = 8;

/// Maximum sequential horizon depth allowed in [`solve_exact_sequential_voi_tree`].
pub const MAX_EXACT_TREE_HORIZON: usize = 4;

/// Maximum rollout horizon supported by [`optimize_sequential_voi_pomdp`].
pub const MAX_ROLLOUT_HORIZON: usize = 3;

/// Maximum beam width used for bounded-horizon rollout when candidate count exceeds 8.
const ROLLOUT_BEAM_WIDTH: usize = 8;

/// Partition tag `"EVSI"` (`0x4556_5349`) for Gaussian conjugate CRN EVSI streams.
const EVSI_MC_PARTITION: u32 = 0x4556_5349;

/// Partition tag `"SVMC"` (`0x5356_4D43`) for sequential POMDP policy CRN MC verification.
const SVOI_MC_PARTITION: u32 = 0x5356_4D43;

/// `1 / sqrt(2 * pi)` computed to full IEEE-754 precision.
const INV_SQRT_2PI: f64 = 0.398_942_280_401_432_7;

/// Unit marker for submodular total curvature `c in [0, 1)` (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurvatureUnit;

/// Unit marker for certified submodular approximation ratios in `(0, 1]` (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApproxRatioUnit;

/// Unit marker for Monte Carlo standard errors in USD millions (`$M`, `L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StdErrorUsdM;

#[inline]
fn canon_bits(v: f64) -> u64 {
    if v == 0.0 {
        0.0_f64.to_bits()
    } else {
        v.to_bits()
    }
}

/// Standard normal PDF `phi(z) = exp(-0.5 * z^2) / sqrt(2*pi)` via `BitwisePortable` `det::exp`.
#[inline]
fn std_normal_pdf(z: f64) -> f64 {
    INV_SQRT_2PI * det::exp(-0.5 * z * z)
}

/// Unit normal linear loss function `L(u) = phi(u) - u * Phi(-u) >= 0` for `u >= 0`.
#[inline]
fn unit_normal_linear_loss(u_abs: f64) -> f64 {
    if u_abs > 30.0 {
        0.0
    } else if u_abs > 7.0 {
        // Asymptotic expansion avoids catastrophic cancellation in the far tail.
        let phi = std_normal_pdf(u_abs);
        phi / (u_abs * u_abs + 2.0)
    } else {
        let phi = std_normal_pdf(u_abs);
        let tail = det::norm_cdf(-u_abs);
        (phi - u_abs * tail).max(0.0)
    }
}

/// Draw one uniform variate in `[0, 1)` from a keyed `PhiloxStream`.
#[inline]
fn next_uniform_01(rng: &mut PhiloxStream) -> f64 {
    ((rng.next_u64() >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
}

// ---------------------------------------------------------------------------
// 1. Exact Closed-Form & Seeded Philox CRN Gaussian-Conjugate EVSI
// ---------------------------------------------------------------------------

/// Input for single-stage Gaussian-conjugate decision-relevant Expected Value of Sample
/// Information (`ΔEVSI`): choose `Proceed` (`theta - K`) vs `Walk Away` (`0`) after observing
/// noisy drill assay / tonnage signal `y = theta + eps`, `theta ~ N(mu0, sigma0^2)`,
/// `eps ~ N(0, sigma_eps^2)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GaussianConjugateEvsiInput {
    pub prior_mean_usd_m: Qty<UsdMillion>,
    pub prior_sd_usd_m: Qty<UsdMillion>,
    pub noise_sd_usd_m: Qty<UsdMillion>,
    pub hurdle_usd_m: Qty<UsdMillion>,
}

/// Exact closed-form Gaussian-conjugate EVSI alongside seeded `Philox4x32-10` antithetic CRN
/// Monte Carlo EVSI and its empirical standard error.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GaussianConjugateEvsiResult {
    pub baseline_value_usd_m: Qty<UsdMillion>,
    pub preposterior_mean_sd_usd_m: Qty<UsdMillion>,
    pub evsi_exact_usd_m: Qty<UsdMillion>,
    pub evpi_usd_m: Qty<UsdMillion>,
    pub evsi_mc_usd_m: Qty<UsdMillion>,
    pub mc_std_error_usd_m: Qty<StdErrorUsdM>,
    pub mc_samples: usize,
}

/// Evaluate exact closed-form Gaussian-conjugate EVSI and verify against antithetic CRN
/// `Philox4x32-10` Monte Carlo draws.
///
/// Exact identity:
/// `M1 = E[theta | y] ~ N(mu0, v^2)` with `v = sigma0^2 / sqrt(sigma0^2 + sigma_eps^2)`,
/// `EVSI = v * [phi(|z|) - |z| * Phi(-|z|)]`, `z = (mu0 - K) / v`.
pub fn evaluate_gaussian_conjugate_evsi(
    input: &GaussianConjugateEvsiInput,
    mc_antithetic_pairs: usize,
    seed_root: u64,
) -> Result<GaussianConjugateEvsiResult, Refusal> {
    let mu0 = input.prior_mean_usd_m.value();
    let s0 = input.prior_sd_usd_m.value();
    let se = input.noise_sd_usd_m.value();
    let k = input.hurdle_usd_m.value();
    if !(mu0.is_finite() && s0.is_finite() && se.is_finite() && k.is_finite()) {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "GaussianConjugateEvsiInput fields must be finite",
        ));
    }
    if s0 <= 0.0 || se <= 0.0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("prior_sd ({s0}) and noise_sd ({se}) must be strictly positive"),
        ));
    }
    if mc_antithetic_pairs < 32 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("mc_antithetic_pairs must be >= 32, got {mc_antithetic_pairs}"),
        ));
    }

    let baseline = (mu0 - k).max(0.0);
    // Scale-normalized hypot formulation avoids underflow/overflow of s0^2 + se^2 at extreme scales.
    let scale = s0.max(se);
    let rs0 = s0 / scale;
    let rse = se / scale;
    let r_var = rs0 * rs0 + rse * rse;
    let r_sd = det::sqrt(r_var);
    let total_sd = scale * r_sd;
    let gain = (rs0 * rs0) / r_var;
    let v = s0 * (rs0 / r_sd);
    let z = if v > 0.0 {
        (mu0 - k).abs() / v
    } else {
        f64::INFINITY
    };
    let evsi_exact = v * unit_normal_linear_loss(z);
    let z_pi = (mu0 - k).abs() / s0;
    let evpi = s0 * unit_normal_linear_loss(z_pi);

    // Randomized stratified antithetic CRN Monte Carlo (`B` independent Philox replicates of
    // `M` equal-probability strata) gives an exact unbiased estimator with O(M^{-3/2}) accuracy
    // and an exact unbiased empirical standard error across independent replicates.
    const STRATIFIED_REPLICATES: usize = 16;
    let strata_per_rep = (mc_antithetic_pairs / STRATIFIED_REPLICATES).max(2);
    let actual_pairs = STRATIFIED_REPLICATES * strata_per_rep;
    let inv_strata = 1.0 / (strata_per_rep as f64);

    let mut rep_means = [0.0_f64; STRATIFIED_REPLICATES];
    for (rep_idx, rep_mean) in rep_means.iter_mut().enumerate() {
        let mut rng = PhiloxStream::new(RngKey {
            seed_root,
            partition: EVSI_MC_PARTITION,
            domain: 0,
            var_group: 0,
            realization: rep_idx as u32,
            brick: 0,
        });
        let mut rep_sum = 0.0_f64;
        for s in 0..strata_per_rep {
            // Strictly inside (s/M, (s+1)/M) via open-interval Philox jitter.
            let jitter = ((rng.next_u64() >> 11) as f64 + 0.5) * (1.0 / ((1u64 << 53) as f64));
            let u = ((s as f64) + jitter) * inv_strata;
            let std_n = det::norm_ppf(u.clamp(1.0e-15, 1.0 - 1.0e-15));
            let y_pos = mu0 + total_sd * std_n;
            let y_neg = mu0 - total_sd * std_n;
            let m1_pos = mu0 + gain * (y_pos - mu0);
            let m1_neg = mu0 + gain * (y_neg - mu0);
            let w = 0.5 * ((m1_pos - k).max(0.0) + (m1_neg - k).max(0.0)) - baseline;
            rep_sum += w;
        }
        *rep_mean = rep_sum * inv_strata;
    }

    let b_f = STRATIFIED_REPLICATES as f64;
    let mean_mc: f64 = rep_means.iter().sum::<f64>() / b_f;
    let var_rep: f64 = rep_means
        .iter()
        .map(|&x| {
            let d = x - mean_mc;
            d * d
        })
        .sum::<f64>()
        / (b_f - 1.0);
    let se_mc = det::sqrt(var_rep.max(0.0) / b_f);

    Ok(GaussianConjugateEvsiResult {
        baseline_value_usd_m: Qty::new(baseline),
        preposterior_mean_sd_usd_m: Qty::new(v),
        evsi_exact_usd_m: Qty::new(evsi_exact),
        evpi_usd_m: Qty::new(evpi),
        evsi_mc_usd_m: Qty::new(mean_mc),
        mc_std_error_usd_m: Qty::new(se_mc),
        mc_samples: actual_pairs * 2,
    })
}

// ---------------------------------------------------------------------------
// 2. NS-09 Dry-Hole Spatial Belief Update (CoxRegional vs SingleTarget)
// ---------------------------------------------------------------------------

/// Result of applying a single negative (dry) drill hole to a [`SpatialIntensityGrid`].
#[derive(Debug, Clone, PartialEq)]
pub struct DryHoleBeliefUpdate {
    pub search_mode: SearchMode,
    pub drilled_target_id: String,
    pub detection_prob: Qty<DetectionProb>,
    pub target_prob_before: Qty<DetectionProb>,
    pub target_prob_after: Qty<DetectionProb>,
    pub target_expected_count_before: Qty<GridExpectedCount>,
    pub target_expected_count_after: Qty<GridExpectedCount>,
    /// Total probability mass transferred to targets other than `drilled_target_id`.
    /// Identically `0.0` under [`SearchMode::CoxRegional`] (`NS-09`).
    pub mass_transferred_elsewhere: Qty<ValueShare>,
    pub updated_grid: SpatialIntensityGrid,
}

/// Apply one dry-hole Bayesian update to a Layer-`K1` [`SpatialIntensityGrid`].
///
/// - Enforces `FMINE-REF-207` on invalid/non-monotone detection thinning (`d <= 0` or `d >= 1`).
/// - Under [`SearchMode::CoxRegional`], strictly obeys `NS-09`: ONLY the drilled target cell
///   updates (`lambda' = lambda * (1 - d)`, `p' = p(1 - d) / (1 - p d)`), while EVERY other
///   target cell remains bit-identical (`mass_transferred_elsewhere == 0.0`).
/// - Under [`SearchMode::SingleTarget`], applies exact Koopman Bayes renormalization across
///   remaining targets.
pub fn apply_dry_hole_update(
    grid: &SpatialIntensityGrid,
    target_id: &str,
    detection_prob: Qty<DetectionProb>,
) -> Result<DryHoleBeliefUpdate, Refusal> {
    grid.validate()?;
    let d = detection_prob.value();
    if !d.is_finite() || d <= 0.0 || d >= 1.0 {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            format!(
                "invalid detection thinning probability {d}: must lie strictly in (0, 1) (detection is never 1 and non-positive thinning is non-monotone)"
            ),
        ));
    }
    let (idx, cell) = grid.find_cell(target_id).ok_or_else(|| {
        Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "target_id '{target_id}' not found in SpatialIntensityGrid '{}'",
                grid.grid_id
            ),
        )
    })?;

    let p_before = cell.prior_presence_prob.value();
    let count_before = cell.expected_undiscovered_count.value();
    let surv = 1.0 - p_before * d;
    if !surv.is_finite() || surv <= 0.0 {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            format!("dry-hole survival probability became non-positive ({surv}) for '{target_id}'"),
        ));
    }

    let mut updated = grid.clone();
    let p_after = (p_before * (1.0 - d)) / surv;
    let count_after = count_before * (1.0 - d);
    updated.cells[idx].prior_presence_prob = Qty::new(p_after);
    updated.cells[idx].expected_undiscovered_count = Qty::new(count_after);
    // Record sensitive negative look on the drilled cell when previously A0/A1/A2.
    let old_pi_lo = updated.cells[idx].manski_pi_lo.value();
    let old_pi_hi = updated.cells[idx].manski_pi_hi.value();
    let new_pi_lo = 1.0 - (1.0 - old_pi_lo) * (1.0 - d);
    let new_pi_hi = 1.0 - (1.0 - old_pi_hi) * (1.0 - d);
    updated.cells[idx].manski_pi_lo = Qty::new(new_pi_lo);
    updated.cells[idx].manski_pi_hi = Qty::new(new_pi_hi.max(new_pi_lo));
    if matches!(
        updated.cells[idx].absence_class,
        AbsenceCode::A0NotLooked | AbsenceCode::A1LookedInsensitive
    ) {
        updated.cells[idx].absence_class = AbsenceCode::A2LookedSensitiveNothing;
    }

    let mut mass_transferred = 0.0_f64;
    match grid.search_mode {
        SearchMode::CoxRegional => {
            // NS-09: zero transfer to any distant target.
            mass_transferred = 0.0;
        }
        SearchMode::SingleTarget => {
            for (j, other) in updated.cells.iter_mut().enumerate() {
                if j == idx {
                    continue;
                }
                let old_p = other.prior_presence_prob.value();
                let new_p = old_p / surv;
                other.prior_presence_prob = Qty::new(new_p);
                mass_transferred += new_p - old_p;
            }
        }
    }
    updated.validate()?;

    Ok(DryHoleBeliefUpdate {
        search_mode: grid.search_mode,
        drilled_target_id: target_id.to_string(),
        detection_prob,
        target_prob_before: Qty::new(p_before),
        target_prob_after: Qty::new(p_after),
        target_expected_count_before: Qty::new(count_before),
        target_expected_count_after: Qty::new(count_after),
        mass_transferred_elsewhere: Qty::new(mass_transferred),
        updated_grid: updated,
    })
}

// ---------------------------------------------------------------------------
// 3. Adaptive Sequential POMDP Drill-Target VOI + Lazy-CELF + (1 - 1/e)
// ---------------------------------------------------------------------------

/// Economic payoff and optional development exercise cost attached to one target cell.
#[derive(Debug, Clone, PartialEq)]
pub struct TargetEconomicSpec {
    pub target_id: String,
    /// Net value in `$M` if target is discovered and developed (`> 0`).
    pub net_value_if_discovered_usd_m: Qty<UsdMillion>,
    /// Optional development exercise hurdle cost `$M` (`>= 0`). When `0.0`, every discovery yields
    /// `net_value_if_discovered_usd_m`; when `> 0.0`, the decision-relevant option payoff is
    /// `max(p_i * V_i - C_dev_i, 0)`.
    pub development_option_cost_usd_m: Qty<UsdMillion>,
}

/// Candidate drill hole (parent collar or conditional daughter wedge) targeting one grid cell.
#[derive(Debug, Clone, PartialEq)]
pub struct SequentialHoleCandidate {
    pub hole_id: String,
    pub pad_id: String,
    /// Parent collar identifier. Empty or equal to `hole_id` for a parent collar; MUST name an
    /// existing non-wedge candidate `hole_id` on the same pad when `is_wedge == true`.
    pub parent_id: String,
    pub is_wedge: bool,
    pub target_id: String,
    /// Conditional target detection probability `d_h in (0, 1)` (strictly `< 1`, `> 0`).
    pub detection_prob: Qty<DetectionProb>,
    /// Incremental drilling cost for this hole (`> 0`).
    pub drill_cost_usd_m: Qty<UsdMillion>,
    /// One-time pad mobilization/setup cost (`>= 0`, paid on first hole drilled from `pad_id`).
    pub pad_setup_cost_usd_m: Qty<UsdMillion>,
    /// One-time parent-collar setup cost (`>= 0`, paid when activating `parent_id`).
    pub parent_setup_cost_usd_m: Qty<UsdMillion>,
}

/// Pad/collar/wedge matroid and budget constraints for sequential drilling.
#[derive(Debug, Clone, PartialEq)]
pub struct SequentialMatroidConstraints {
    pub budget_usd_m: Qty<UsdMillion>,
    pub max_holes: usize,
    /// Optional partition-matroid cap per `pad_id` (`>= 1` per listed pad).
    pub max_per_pad: BTreeMap<String, usize>,
    /// Maximum daughter wedges permitted per parent collar.
    pub max_wedges_per_parent: usize,
}

/// Mandatory Unknown-Unknown (UU) decision allowance (`INV-015`).
///
/// Missing UU allowance is refused fail-closed with `FMINE-REF-204` (`UnbudgetedUnknowns204`).
#[derive(Debug, Clone, PartialEq)]
pub struct UnknownUnknownAllowance {
    pub allowance_id: String,
    /// Monetary UU flip buffer (`$M`, `>= 0`) deducted from the top-vs-runner-up VOI margin.
    pub uu_penalty_usd_m: Qty<UsdMillion>,
    /// Model-error detection haircut fraction in `[0, 1)`.
    pub uu_detection_haircut: Qty<ValueShare>,
}

/// Configuration for [`optimize_sequential_voi_pomdp`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SequentialVoiConfig {
    /// Bounded POMDP rollout lookahead horizon (`1` = myopic, `2..=3` = adaptive tree rollout).
    pub rollout_horizon: usize,
    /// Seeded `Philox4x32-10` CRN Monte Carlo episodes verifying expected policy VOI (`>= 64`).
    pub crn_mc_samples: usize,
    pub seed_root: u64,
}

impl Default for SequentialVoiConfig {
    fn default() -> Self {
        Self {
            rollout_horizon: 2,
            crn_mc_samples: 512,
            seed_root: 0x5356_4F49_0000_0001,
        }
    }
}

/// Complete sequential POMDP drill-target VOI problem coupled to Layer-`K1` [`SpatialIntensityGrid`].
#[derive(Debug, Clone, PartialEq)]
pub struct SequentialVoiProblem {
    pub grid: SpatialIntensityGrid,
    pub targets: Vec<TargetEconomicSpec>,
    pub candidates: Vec<SequentialHoleCandidate>,
    pub constraints: SequentialMatroidConstraints,
    /// Mandatory `INV-015` UU allowance (`None` refuses with `FMINE-REF-204`).
    pub uu_allowance: Option<UnknownUnknownAllowance>,
}

/// One selected drill step in the lazy-CELF submodular trace.
#[derive(Debug, Clone, PartialEq)]
pub struct SequentialStepRecord {
    pub step_index: usize,
    pub hole_id: String,
    pub pad_id: String,
    pub target_id: String,
    pub is_wedge: bool,
    pub target_absence_class: AbsenceCode,
    pub incremental_cost_usd_m: Qty<UsdMillion>,
    pub marginal_evsi_usd_m: Qty<UsdMillion>,
    pub cumulative_evsi_usd_m: Qty<UsdMillion>,
}

/// Certified sequential POMDP drill-target VOI output (`SVOI` v1 BLAKE3 digest).
#[derive(Debug, Clone, PartialEq)]
pub struct SequentialVoiCertificate {
    pub grid_id: String,
    pub search_mode: SearchMode,
    pub rollout_horizon: usize,
    pub selected_steps: Vec<SequentialStepRecord>,
    pub recommended_first_hole_id: Option<String>,
    pub runner_up_first_hole_id: Option<String>,
    pub celf_expected_voi_usd_m: Qty<UsdMillion>,
    pub myopic_expected_voi_usd_m: Qty<UsdMillion>,
    pub adaptive_pomdp_voi_usd_m: Qty<UsdMillion>,
    pub mc_expected_voi_usd_m: Qty<UsdMillion>,
    pub mc_std_error_usd_m: Qty<StdErrorUsdM>,
    pub total_cost_usd_m: Qty<UsdMillion>,
    pub celf_marginal_evals: usize,
    pub naive_greedy_marginal_evals: usize,
    pub submodular_curvature: Qty<CurvatureUnit>,
    pub nemhauser_wolsey_ratio: Qty<ApproxRatioUnit>,
    pub certified_approximation_ratio: Qty<ApproxRatioUnit>,
    pub online_submodular_upper_bound_usd_m: Qty<UsdMillion>,
    pub manski_voi_lower_usd_m: Qty<UsdMillion>,
    pub manski_voi_upper_usd_m: Qty<UsdMillion>,
    pub uu_allowance_id: String,
    pub uu_flip_margin_usd_m: Qty<UsdMillion>,
    pub decision_flips_under_uu: bool,
    /// Always `"uncalibrated"` until out-of-sample drill outcomes are scored (`INV-006`).
    pub calibration_status: &'static str,
    pub evidence_class: EvidenceClass,
    /// `INV-002` structural no-claim boundary: ALWAYS `false`.
    pub reserve_disclosure_claim: bool,
    /// `INV-002` structural no-claim boundary: ALWAYS `false`.
    pub execution_authorized: bool,
    /// `INV-002` structural no-claim boundary: ALWAYS `false`.
    pub geotechnical_signoff: bool,
    /// `INV-002` structural no-claim boundary: ALWAYS `false`.
    pub regulatory_compliance_claim: bool,
    pub source_grid_digest: Digest32,
    pub certificate_digest: Digest32,
}

/// Exhaustive small-tree brute-force oracle for verifying `(1 − 1/e)` & adaptive POMDP optimality.
#[derive(Debug, Clone, PartialEq)]
pub struct ExactSequentialVoiOracle {
    pub exact_non_adaptive_opt_usd_m: Qty<UsdMillion>,
    pub exact_non_adaptive_holes: Vec<String>,
    pub exact_adaptive_pomdp_opt_usd_m: Qty<UsdMillion>,
    pub exact_adaptive_first_hole: Option<String>,
    pub states_evaluated: usize,
}

/// Internal validated representation used by lazy-CELF, Bellman rollout, and brute-force oracle.
struct CompiledProblem {
    search_mode: SearchMode,
    target_probs: Vec<f64>,
    target_probs_manski_lo: Vec<f64>,
    target_values: Vec<f64>,
    target_dev_costs: Vec<f64>,
    target_discovery_payoffs: Vec<f64>,
    target_absence: Vec<AbsenceCode>,
    cand_target_idx: Vec<usize>,
    cand_parent_idx: Vec<Option<usize>>,
    cand_d: Vec<f64>,
    cand_drill_cost: Vec<f64>,
    cand_pad_setup: Vec<f64>,
    cand_parent_setup: Vec<f64>,
    cand_pad_ids: Vec<String>,
    cand_hole_ids: Vec<String>,
    cand_target_ids: Vec<String>,
    cand_is_wedge: Vec<bool>,
    budget: f64,
    max_holes: usize,
    max_per_pad: BTreeMap<String, usize>,
    max_wedges_per_parent: usize,
    uu_allowance_id: String,
    uu_penalty: f64,
    uu_haircut: f64,
    has_setup_costs: bool,
    has_wedge_deps: bool,
}

fn compile_and_validate(problem: &SequentialVoiProblem) -> Result<CompiledProblem, Refusal> {
    // INV-015: mandatory Unknown-Unknown allowance before any decision-facing VOI output.
    let uu = problem.uu_allowance.as_ref().ok_or_else(|| {
        Refusal::new(
            RefusalCode::UnbudgetedUnknowns204,
            "INV-015 violation: SequentialVoiProblem requires an explicit UnknownUnknownAllowance (FMINE-REF-204)",
        )
    })?;
    let uu_pen = uu.uu_penalty_usd_m.value();
    let uu_haircut = uu.uu_detection_haircut.value();
    if uu.allowance_id.trim().is_empty()
        || !uu_pen.is_finite()
        || uu_pen < 0.0
        || !uu_haircut.is_finite()
        || !(0.0..1.0).contains(&uu_haircut)
    {
        return Err(Refusal::new(
            RefusalCode::UnbudgetedUnknowns204,
            "UnknownUnknownAllowance requires non-empty id, finite uu_penalty >= 0, and uu_detection_haircut in [0, 1)",
        ));
    }

    problem.grid.validate()?;
    let budget = problem.constraints.budget_usd_m.value();
    if !budget.is_finite() || budget <= 0.0 || problem.constraints.max_holes == 0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "SequentialMatroidConstraints requires budget_usd_m > 0 and max_holes >= 1",
        ));
    }
    for (pad, &cap) in &problem.constraints.max_per_pad {
        if pad.trim().is_empty() || cap == 0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("max_per_pad cap for '{pad}' must be non-empty and >= 1"),
            ));
        }
    }
    if problem.targets.is_empty() || problem.candidates.is_empty() {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "SequentialVoiProblem requires at least one target and one candidate hole",
        ));
    }

    // Validate absence thinning consistency on every grid cell (FMINE-REF-207 on invalid thinning).
    let mut cell_lookup: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, cell) in problem.grid.cells.iter().enumerate() {
        let pi_lo = cell.manski_pi_lo.value();
        let pi_hi = cell.manski_pi_hi.value();
        if cell.absence_class == AbsenceCode::A4EffortSuspectedUnrecorded && pi_hi <= pi_lo {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!(
                    "cell '{}' marked A4EffortSuspectedUnrecorded has degenerate Manski thinning interval [{pi_lo}, {pi_hi}]",
                    cell.target_id
                ),
            ));
        }
        cell_lookup.insert(cell.target_id.as_str(), i);
    }

    let n_targets = problem.grid.cells.len();
    let mut target_values = vec![0.0_f64; n_targets];
    let mut target_dev_costs = vec![0.0_f64; n_targets];
    let mut target_discovery_payoffs = vec![0.0_f64; n_targets];
    let mut seen_target_specs = BTreeSet::new();
    for t in &problem.targets {
        let &idx = cell_lookup.get(t.target_id.as_str()).ok_or_else(|| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "TargetEconomicSpec '{}' not found in SpatialIntensityGrid",
                    t.target_id
                ),
            )
        })?;
        if !seen_target_specs.insert(idx) {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("duplicate TargetEconomicSpec for '{}'", t.target_id),
            ));
        }
        let v = t.net_value_if_discovered_usd_m.value();
        let c_dev = t.development_option_cost_usd_m.value();
        if !v.is_finite() || v <= 0.0 || !c_dev.is_finite() || c_dev < 0.0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "invalid economic values for target '{}': V={v}, C_dev={c_dev}",
                    t.target_id
                ),
            ));
        }
        target_values[idx] = v;
        target_dev_costs[idx] = c_dev;
        target_discovery_payoffs[idx] = (v - c_dev).max(0.0);
    }

    let mut target_probs = Vec::with_capacity(n_targets);
    let mut target_probs_manski_lo = Vec::with_capacity(n_targets);
    let mut target_absence = Vec::with_capacity(n_targets);
    for cell in &problem.grid.cells {
        let p = cell.prior_presence_prob.value();
        let pi_lo = cell.manski_pi_lo.value();
        let pi_hi = cell.manski_pi_hi.value();
        let p_manski_lo = if cell.absence_class == AbsenceCode::A4EffortSuspectedUnrecorded {
            if pi_hi >= 1.0 - 1.0e-12 {
                0.0
            } else {
                let denom = (1.0 - pi_lo).max(1.0e-12);
                let ratio = ((1.0 - pi_hi) / denom).clamp(0.0, 1.0);
                // Undiscovered rate shrinks by (1 - pi_hi)/(1 - pi_lo) under maximal unrecorded effort.
                let lam = cell.expected_undiscovered_count.value() * ratio;
                match problem.grid.search_mode {
                    SearchMode::CoxRegional => 1.0 - det::exp(-lam),
                    SearchMode::SingleTarget => p * ratio,
                }
            }
        } else {
            p
        };
        target_probs.push(p);
        target_probs_manski_lo.push(p_manski_lo);
        target_absence.push(cell.absence_class);
    }

    // Index all candidate holes first to resolve parent-wedge dependencies cleanly.
    let mut hole_idx_by_id: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, c) in problem.candidates.iter().enumerate() {
        if c.hole_id.trim().is_empty() || c.pad_id.trim().is_empty() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("candidate {i} requires non-empty hole_id and pad_id"),
            ));
        }
        if hole_idx_by_id.insert(c.hole_id.as_str(), i).is_some() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("duplicate candidate hole_id '{}'", c.hole_id),
            ));
        }
    }

    let m = problem.candidates.len();
    let mut cand_target_idx = Vec::with_capacity(m);
    let mut cand_parent_idx = Vec::with_capacity(m);
    let mut cand_d = Vec::with_capacity(m);
    let mut cand_drill_cost = Vec::with_capacity(m);
    let mut cand_pad_setup = Vec::with_capacity(m);
    let mut cand_parent_setup = Vec::with_capacity(m);
    let mut cand_pad_ids = Vec::with_capacity(m);
    let mut cand_hole_ids = Vec::with_capacity(m);
    let mut cand_target_ids = Vec::with_capacity(m);
    let mut cand_is_wedge = Vec::with_capacity(m);
    let mut has_setup_costs = false;
    let mut has_wedge_deps = false;
    let mut pad_setup_by_pad: BTreeMap<&str, f64> = BTreeMap::new();

    for c in &problem.candidates {
        let &t_idx = cell_lookup.get(c.target_id.as_str()).ok_or_else(|| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "candidate '{}' references unknown target '{}'",
                    c.hole_id, c.target_id
                ),
            )
        })?;
        let d = c.detection_prob.value();
        if !d.is_finite() || d <= 0.0 || d >= 1.0 {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!(
                    "candidate '{}': invalid detection thinning probability {d} (must be strictly in (0, 1))",
                    c.hole_id
                ),
            ));
        }
        let dc = c.drill_cost_usd_m.value();
        let ps = c.pad_setup_cost_usd_m.value();
        let prs = c.parent_setup_cost_usd_m.value();
        if !dc.is_finite()
            || dc <= 0.0
            || !ps.is_finite()
            || ps < 0.0
            || !prs.is_finite()
            || prs < 0.0
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("candidate '{}' has invalid costs", c.hole_id),
            ));
        }
        if !c.is_wedge {
            if let Some(&prev_ps) = pad_setup_by_pad.get(c.pad_id.as_str()) {
                if (prev_ps - ps).abs() > 1.0e-12 * prev_ps.abs().max(ps.abs()).max(1.0) {
                    return Err(Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        format!(
                            "pad '{}' has inconsistent pad_setup_cost_usd_m across parent candidates ({prev_ps} vs {ps})",
                            c.pad_id
                        ),
                    ));
                }
            } else {
                pad_setup_by_pad.insert(c.pad_id.as_str(), ps);
            }
        }
        if ps > 0.0 || prs > 0.0 {
            has_setup_costs = true;
        }
        let parent_idx = if c.is_wedge {
            has_wedge_deps = true;
            let &p_i = hole_idx_by_id.get(c.parent_id.as_str()).ok_or_else(|| {
                Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "wedge '{}' references missing parent_id '{}'",
                        c.hole_id, c.parent_id
                    ),
                )
            })?;
            if problem.candidates[p_i].is_wedge {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "wedge '{}' parent '{}' cannot itself be a wedge",
                        c.hole_id, c.parent_id
                    ),
                ));
            }
            if problem.candidates[p_i].pad_id != c.pad_id {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "wedge '{}' pad '{}' must match parent '{}' pad '{}'",
                        c.hole_id, c.pad_id, c.parent_id, problem.candidates[p_i].pad_id
                    ),
                ));
            }
            Some(p_i)
        } else {
            if !c.parent_id.is_empty() && c.parent_id != c.hole_id {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "non-wedge parent collar '{}' must leave parent_id empty or equal to hole_id, got '{}'",
                        c.hole_id, c.parent_id
                    ),
                ));
            }
            None
        };
        cand_target_idx.push(t_idx);
        cand_parent_idx.push(parent_idx);
        cand_d.push(d);
        cand_drill_cost.push(dc);
        cand_pad_setup.push(ps);
        cand_parent_setup.push(prs);
        cand_pad_ids.push(c.pad_id.clone());
        cand_hole_ids.push(c.hole_id.clone());
        cand_target_ids.push(c.target_id.clone());
        cand_is_wedge.push(c.is_wedge);
    }

    Ok(CompiledProblem {
        search_mode: problem.grid.search_mode,
        target_probs,
        target_probs_manski_lo,
        target_values,
        target_dev_costs,
        target_discovery_payoffs,
        target_absence,
        cand_target_idx,
        cand_parent_idx,
        cand_d,
        cand_drill_cost,
        cand_pad_setup,
        cand_parent_setup,
        cand_pad_ids,
        cand_hole_ids,
        cand_target_ids,
        cand_is_wedge,
        budget,
        max_holes: problem.constraints.max_holes,
        max_per_pad: problem.constraints.max_per_pad.clone(),
        max_wedges_per_parent: problem.constraints.max_wedges_per_parent,
        uu_allowance_id: uu.allowance_id.clone(),
        uu_penalty: uu_pen,
        uu_haircut,
        has_setup_costs,
        has_wedge_deps,
    })
}

/// Submodular non-adaptive coverage objective `F(S) = sum_i p_i * w_i * (1 - prod_{h in S_i}(1 - d_h))`.
fn eval_submodular_coverage(cp: &CompiledProblem, probs: &[f64], selected: &[usize]) -> f64 {
    let n = probs.len();
    let mut miss_prod = vec![1.0_f64; n];
    for &h in selected {
        let t = cp.cand_target_idx[h];
        miss_prod[t] *= 1.0 - cp.cand_d[h];
    }
    let mut total = 0.0_f64;
    for i in 0..n {
        total += probs[i] * cp.target_discovery_payoffs[i] * (1.0 - miss_prod[i]);
    }
    total
}

/// Exact marginal gain of adding candidate `h` given per-target current miss product `miss_prod`.
#[inline]
fn marginal_submodular_gain(
    cp: &CompiledProblem,
    probs: &[f64],
    miss_prod: &[f64],
    h: usize,
) -> f64 {
    let t = cp.cand_target_idx[h];
    probs[t] * cp.target_discovery_payoffs[t] * miss_prod[t] * cp.cand_d[h]
}

/// Compute exact total submodular curvature `c = max_{e} (1 - prod_{h in Omega_{t(e)} \ {e}}(1 - d_h))`.
fn compute_exact_curvature(cp: &CompiledProblem) -> f64 {
    let n = cp.target_probs.len();
    let mut total_miss = vec![1.0_f64; n];
    for h in 0..cp.cand_d.len() {
        let t = cp.cand_target_idx[h];
        total_miss[t] *= 1.0 - cp.cand_d[h];
    }
    let mut max_c = 0.0_f64;
    for h in 0..cp.cand_d.len() {
        let t = cp.cand_target_idx[h];
        if cp.target_probs[t] * cp.target_discovery_payoffs[t] <= 0.0 {
            continue;
        }
        let others_miss = total_miss[t] / (1.0 - cp.cand_d[h]);
        let c_e = (1.0 - others_miss).clamp(0.0, 1.0);
        if c_e > max_c {
            max_c = c_e;
        }
    }
    max_c
}

/// Incremental cost of adding hole `h` given currently activated pads and parents.
fn incremental_cost(
    cp: &CompiledProblem,
    h: usize,
    active_pads: &BTreeSet<String>,
    active_parents: &BTreeSet<usize>,
) -> f64 {
    let mut cost = cp.cand_drill_cost[h];
    if !active_pads.contains(&cp.cand_pad_ids[h]) {
        cost += cp.cand_pad_setup[h];
    }
    if !cp.cand_is_wedge[h] && !active_parents.contains(&h) {
        cost += cp.cand_parent_setup[h];
    }
    cost
}

#[derive(Debug, Clone)]
struct CelfEntry {
    score: f64,
    gain: f64,
    hole_idx: usize,
    hole_id: String,
    evaluated_round: usize,
}

impl PartialEq for CelfEntry {
    fn eq(&self, other: &Self) -> bool {
        self.score.to_bits() == other.score.to_bits() && self.hole_id == other.hole_id
    }
}
impl Eq for CelfEntry {}

impl PartialOrd for CelfEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for CelfEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        self.score
            .total_cmp(&other.score)
            .then_with(|| other.hole_id.cmp(&self.hole_id))
    }
}

/// Run lazy-CELF submodular greedy under budget + cardinality + pad-partition + parent-wedge constraints.
struct CelfRun {
    steps: Vec<SequentialStepRecord>,
    selected_indices: Vec<usize>,
    miss_prod: Vec<f64>,
    total_voi: f64,
    total_cost: f64,
    celf_evals: usize,
    naive_evals: usize,
}

fn run_lazy_celf(cp: &CompiledProblem, probs: &[f64]) -> CelfRun {
    let n = probs.len();
    let m = cp.cand_d.len();
    let mut miss_prod = vec![1.0_f64; n];
    let mut selected_indices = Vec::new();
    let mut selected_set = BTreeSet::new();
    let mut active_pads: BTreeSet<String> = BTreeSet::new();
    let mut active_parents: BTreeSet<usize> = BTreeSet::new();
    let mut pad_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut parent_wedge_counts: BTreeMap<usize, usize> = BTreeMap::new();
    let mut spent = 0.0_f64;
    let mut cumulative_voi = 0.0_f64;
    let mut steps = Vec::new();
    let mut celf_evals = 0usize;
    let mut naive_evals = 0usize;

    // Seed heap with all root (non-wedge) candidates; daughter wedges push dynamically when parent activates.
    let mut heap: BinaryHeap<CelfEntry> = BinaryHeap::new();
    for h in 0..m {
        if cp.cand_is_wedge[h] {
            continue;
        }
        let gain = marginal_submodular_gain(cp, probs, &miss_prod, h);
        celf_evals += 1;
        heap.push(CelfEntry {
            score: gain,
            gain,
            hole_idx: h,
            hole_id: cp.cand_hole_ids[h].clone(),
            evaluated_round: 0,
        });
    }

    for round in 1..=cp.max_holes {
        // Count how many feasible undrilled holes a naive greedy scan would evaluate this round.
        let mut feasible_count = 0usize;
        for h in 0..m {
            if is_hole_feasible(
                cp,
                h,
                &selected_set,
                &active_pads,
                &active_parents,
                &pad_counts,
                &parent_wedge_counts,
                cp.budget - spent,
            ) {
                feasible_count += 1;
            }
        }
        if feasible_count == 0 {
            break;
        }
        naive_evals += feasible_count;

        let mut chosen: Option<(usize, f64, f64)> = None;
        let mut deferred_infeasible = Vec::new();
        while let Some(top) = heap.pop() {
            let h = top.hole_idx;
            if selected_set.contains(&h) {
                continue;
            }
            if !is_hole_feasible(
                cp,
                h,
                &selected_set,
                &active_pads,
                &active_parents,
                &pad_counts,
                &parent_wedge_counts,
                cp.budget - spent,
            ) {
                deferred_infeasible.push(top);
                continue;
            }
            // If already freshly evaluated on this round (or first round where round==1 and evaluated_round==0),
            // by submodularity no remaining entry can exceed top.score.
            if top.evaluated_round == round || (round == 1 && top.evaluated_round == 0) {
                let inc_cost = incremental_cost(cp, h, &active_pads, &active_parents);
                if top.gain > 0.0 {
                    chosen = Some((h, top.gain, inc_cost));
                }
                break;
            }
            // Lazy re-evaluation.
            let fresh_gain = marginal_submodular_gain(cp, probs, &miss_prod, h);
            celf_evals += 1;
            heap.push(CelfEntry {
                score: fresh_gain,
                gain: fresh_gain,
                hole_idx: h,
                hole_id: cp.cand_hole_ids[h].clone(),
                evaluated_round: round,
            });
        }
        // Keep deferred entries out (budget/matroid caps are monotone decreasing in feasibility).
        drop(deferred_infeasible);

        let Some((h, gain, inc_cost)) = chosen else {
            break;
        };

        selected_set.insert(h);
        selected_indices.push(h);
        spent += inc_cost;
        cumulative_voi += gain;
        let t = cp.cand_target_idx[h];
        miss_prod[t] *= 1.0 - cp.cand_d[h];
        active_pads.insert(cp.cand_pad_ids[h].clone());
        *pad_counts.entry(cp.cand_pad_ids[h].clone()).or_insert(0) += 1;
        if let Some(p_i) = cp.cand_parent_idx[h] {
            *parent_wedge_counts.entry(p_i).or_insert(0) += 1;
        } else {
            active_parents.insert(h);
            // Unlock daughter wedges belonging to newly activated parent `h`.
            for w in 0..m {
                if cp.cand_parent_idx[w] == Some(h) && !selected_set.contains(&w) {
                    let w_gain = marginal_submodular_gain(cp, probs, &miss_prod, w);
                    celf_evals += 1;
                    heap.push(CelfEntry {
                        score: w_gain,
                        gain: w_gain,
                        hole_idx: w,
                        hole_id: cp.cand_hole_ids[w].clone(),
                        evaluated_round: round,
                    });
                }
            }
        }

        steps.push(SequentialStepRecord {
            step_index: steps.len(),
            hole_id: cp.cand_hole_ids[h].clone(),
            pad_id: cp.cand_pad_ids[h].clone(),
            target_id: cp.cand_target_ids[h].clone(),
            is_wedge: cp.cand_is_wedge[h],
            target_absence_class: cp.target_absence[t],
            incremental_cost_usd_m: Qty::new(inc_cost),
            marginal_evsi_usd_m: Qty::new(gain),
            cumulative_evsi_usd_m: Qty::new(cumulative_voi),
        });
    }

    CelfRun {
        steps,
        selected_indices,
        miss_prod,
        total_voi: cumulative_voi,
        total_cost: spent,
        celf_evals,
        naive_evals,
    }
}

#[allow(clippy::too_many_arguments)]
fn is_hole_feasible(
    cp: &CompiledProblem,
    h: usize,
    selected: &BTreeSet<usize>,
    active_pads: &BTreeSet<String>,
    active_parents: &BTreeSet<usize>,
    pad_counts: &BTreeMap<String, usize>,
    parent_wedge_counts: &BTreeMap<usize, usize>,
    remaining_budget: f64,
) -> bool {
    if selected.contains(&h) {
        return false;
    }
    if let Some(&cap) = cp.max_per_pad.get(&cp.cand_pad_ids[h])
        && pad_counts.get(&cp.cand_pad_ids[h]).copied().unwrap_or(0) >= cap
    {
        return false;
    }
    if let Some(p_i) = cp.cand_parent_idx[h] {
        if !active_parents.contains(&p_i) {
            return false;
        }
        if parent_wedge_counts.get(&p_i).copied().unwrap_or(0) >= cp.max_wedges_per_parent {
            return false;
        }
    }
    let cost = incremental_cost(cp, h, active_pads, active_parents);
    cost <= remaining_budget + 1.0e-12
}

/// Online Nemhauser–Wolsey submodular dual upper bound:
/// `F(OPT) <= F(S ∪ OPT) <= F(S) + max_{A in M, A ∩ S = ∅} sum_{e in A} Delta(e | S)`.
fn compute_online_submodular_upper_bound(
    cp: &CompiledProblem,
    probs: &[f64],
    celf: &CelfRun,
) -> f64 {
    let selected_set: BTreeSet<usize> = celf.selected_indices.iter().copied().collect();
    let mut gains: Vec<(f64, usize)> = (0..cp.cand_d.len())
        .filter(|h| !selected_set.contains(h))
        .map(|h| (marginal_submodular_gain(cp, probs, &celf.miss_prod, h), h))
        .collect();
    gains.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| cp.cand_hole_ids[a.1].cmp(&cp.cand_hole_ids[b.1]))
    });

    // Exact modular maximization over cardinality + pad-partition matroid (valid relaxation of budget + wedges).
    let mut taken = 0usize;
    let mut pad_used: BTreeMap<&str, usize> = BTreeMap::new();
    let mut bonus = 0.0_f64;
    for (g, h) in gains {
        if taken >= cp.max_holes || g <= 0.0 {
            break;
        }
        let pad = cp.cand_pad_ids[h].as_str();
        if let Some(&cap) = cp.max_per_pad.get(pad)
            && pad_used.get(pad).copied().unwrap_or(0) >= cap
        {
            continue;
        }
        *pad_used.entry(pad).or_insert(0) += 1;
        taken += 1;
        bonus += g;
    }
    celf.total_voi + bonus
}

// ---------------------------------------------------------------------------
// 4. Adaptive POMDP Belief State & Bounded-Horizon Bellman Rollout
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct PomdpBelief {
    probs: Vec<f64>,
    discovered: Vec<bool>,
    drilled: BTreeSet<usize>,
    active_pads: BTreeSet<String>,
    active_parents: BTreeSet<usize>,
    pad_counts: BTreeMap<String, usize>,
    parent_wedge_counts: BTreeMap<usize, usize>,
    remaining_budget: f64,
    remaining_holes: usize,
}

impl PomdpBelief {
    fn initial(cp: &CompiledProblem, probs: &[f64]) -> Self {
        Self {
            probs: probs.to_vec(),
            discovered: vec![false; probs.len()],
            drilled: BTreeSet::new(),
            active_pads: BTreeSet::new(),
            active_parents: BTreeSet::new(),
            pad_counts: BTreeMap::new(),
            parent_wedge_counts: BTreeMap::new(),
            remaining_budget: cp.budget,
            remaining_holes: cp.max_holes,
        }
    }

    fn feasible_actions(&self, cp: &CompiledProblem) -> Vec<usize> {
        if self.remaining_holes == 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        for h in 0..cp.cand_d.len() {
            if is_hole_feasible(
                cp,
                h,
                &self.drilled,
                &self.active_pads,
                &self.active_parents,
                &self.pad_counts,
                &self.parent_wedge_counts,
                self.remaining_budget,
            ) {
                out.push(h);
            }
        }
        out
    }

    /// Immediate one-step decision-relevant `ΔEVSI(h | H_t)` and hit/miss belief transitions.
    fn step_action(
        &self,
        cp: &CompiledProblem,
        h: usize,
        detection_scale: f64,
    ) -> (f64, f64, PomdpBelief, PomdpBelief) {
        let t = cp.cand_target_idx[h];
        let d = (cp.cand_d[h] * detection_scale).clamp(1.0e-12, 1.0 - 1.0e-12);
        let p_t = if self.discovered[t] {
            0.0
        } else {
            self.probs[t]
        };
        let p_hit = (p_t * d).clamp(0.0, 1.0);
        let p_miss = (1.0 - p_hit).max(0.0);

        let v_t = cp.target_values[t];
        let c_dev = cp.target_dev_costs[t];
        let p_miss_t = if p_miss > 1.0e-15 {
            (p_t * (1.0 - d)) / p_miss
        } else {
            0.0
        };
        let immediate_evsi = if self.discovered[t] {
            0.0
        } else if c_dev == 0.0 {
            p_hit * v_t
        } else {
            let u_before = (p_t * v_t - c_dev).max(0.0);
            let u_hit = (v_t - c_dev).max(0.0);
            let u_miss = (p_miss_t * v_t - c_dev).max(0.0);
            (p_hit * u_hit + p_miss * u_miss - u_before).max(0.0)
        };

        let cost = incremental_cost(cp, h, &self.active_pads, &self.active_parents);
        let mut base_next = self.clone();
        base_next.drilled.insert(h);
        base_next.active_pads.insert(cp.cand_pad_ids[h].clone());
        *base_next
            .pad_counts
            .entry(cp.cand_pad_ids[h].clone())
            .or_insert(0) += 1;
        if let Some(p_i) = cp.cand_parent_idx[h] {
            *base_next.parent_wedge_counts.entry(p_i).or_insert(0) += 1;
        } else {
            base_next.active_parents.insert(h);
        }
        base_next.remaining_budget = (base_next.remaining_budget - cost).max(0.0);
        base_next.remaining_holes = base_next.remaining_holes.saturating_sub(1);

        let mut hit_state = base_next.clone();
        hit_state.discovered[t] = true;
        hit_state.probs[t] = 1.0;
        if cp.search_mode == SearchMode::SingleTarget {
            for (j, p) in hit_state.probs.iter_mut().enumerate() {
                if j != t {
                    *p = 0.0;
                }
            }
        }

        let mut miss_state = base_next;
        miss_state.probs[t] = p_miss_t;
        if cp.search_mode == SearchMode::SingleTarget && p_miss > 1.0e-15 {
            for (j, p) in miss_state.probs.iter_mut().enumerate() {
                if j != t && !miss_state.discovered[j] {
                    *p = (*p / p_miss).min(1.0);
                }
            }
        }
        // Under SearchMode::CoxRegional, miss_state.probs[j] for j != t is untouched (NS-09).

        (immediate_evsi, p_hit, hit_state, miss_state)
    }
}

/// Evaluate Bellman value `V_h(b)` and best action over remaining horizon `horizon` (exact for
/// `actions.len() <= ROLLOUT_BEAM_WIDTH`, beam-pruned above for bounded runtime).
fn bellman_rollout(
    cp: &CompiledProblem,
    belief: &PomdpBelief,
    horizon: usize,
    detection_scale: f64,
    use_beam: bool,
    states_visited: &mut usize,
) -> (f64, Option<usize>) {
    *states_visited += 1;
    if horizon == 0 || belief.remaining_holes == 0 {
        return (0.0, None);
    }
    let mut actions = belief.feasible_actions(cp);
    if actions.is_empty() {
        return (0.0, None);
    }
    if use_beam && actions.len() > ROLLOUT_BEAM_WIDTH && horizon > 1 {
        let mut ranked: Vec<(f64, usize)> = actions
            .iter()
            .map(|&h| {
                let (imm, _, _, _) = belief.step_action(cp, h, detection_scale);
                // Add small tie-break boost for parent holes that unlock wedges.
                let wedge_bonus = if !cp.cand_is_wedge[h] && cp.cand_parent_idx.contains(&Some(h)) {
                    1.0e-6
                } else {
                    0.0
                };
                (imm + wedge_bonus, h)
            })
            .collect();
        ranked.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then_with(|| cp.cand_hole_ids[a.1].cmp(&cp.cand_hole_ids[b.1]))
        });
        ranked.truncate(ROLLOUT_BEAM_WIDTH);
        actions = ranked.into_iter().map(|(_, h)| h).collect();
    }

    let mut best_val = f64::NEG_INFINITY;
    let mut best_act: Option<usize> = None;
    for h in actions {
        let q = bellman_q_value(
            cp,
            belief,
            h,
            horizon,
            detection_scale,
            use_beam,
            states_visited,
        );
        let better = match best_act {
            None => true,
            Some(prev) => {
                q > best_val + 1.0e-12
                    || ((q - best_val).abs() <= 1.0e-12
                        && cp.cand_hole_ids[h] < cp.cand_hole_ids[prev])
            }
        };
        if better {
            best_val = q;
            best_act = Some(h);
        }
    }
    (best_val.max(0.0), best_act)
}

fn bellman_q_value(
    cp: &CompiledProblem,
    belief: &PomdpBelief,
    h: usize,
    horizon: usize,
    detection_scale: f64,
    use_beam: bool,
    states_visited: &mut usize,
) -> f64 {
    let (imm, p_hit, hit_state, miss_state) = belief.step_action(cp, h, detection_scale);
    if horizon <= 1 {
        return imm;
    }
    let p_miss = (1.0 - p_hit).max(0.0);
    let v_hit = if p_hit > 1.0e-15 {
        bellman_rollout(
            cp,
            &hit_state,
            horizon - 1,
            detection_scale,
            use_beam,
            states_visited,
        )
        .0
    } else {
        0.0
    };
    let v_miss = if p_miss > 1.0e-15 {
        bellman_rollout(
            cp,
            &miss_state,
            horizon - 1,
            detection_scale,
            use_beam,
            states_visited,
        )
        .0
    } else {
        0.0
    };
    imm + p_hit * v_hit + p_miss * v_miss
}

/// Seeded `Philox4x32-10` CRN Monte Carlo verification of the selected non-adaptive sequence
/// against true latent target presence realizations (`CoxRegional` independent Bernoulli vs
/// `SingleTarget` categorical).
fn crn_mc_verify_sequence(
    cp: &CompiledProblem,
    probs: &[f64],
    selected: &[usize],
    n_samples: usize,
    seed_root: u64,
) -> (f64, f64) {
    let n = probs.len();
    let mut miss_prod = vec![1.0_f64; n];
    for &h in selected {
        let t = cp.cand_target_idx[h];
        miss_prod[t] *= 1.0 - cp.cand_d[h];
    }
    let mut rng = PhiloxStream::new(RngKey {
        seed_root,
        partition: SVOI_MC_PARTITION,
        domain: 0,
        var_group: 0,
        realization: 0,
        brick: 0,
    });
    let mut sum = 0.0_f64;
    let mut sum_sq = 0.0_f64;
    for _ in 0..n_samples {
        let mut realized_val = 0.0_f64;
        match cp.search_mode {
            SearchMode::CoxRegional => {
                for i in 0..n {
                    let u_pres = next_uniform_01(&mut rng);
                    let u_det = next_uniform_01(&mut rng);
                    if u_pres < probs[i] && u_det < (1.0 - miss_prod[i]) {
                        realized_val += cp.target_discovery_payoffs[i];
                    }
                }
            }
            SearchMode::SingleTarget => {
                let u_pres = next_uniform_01(&mut rng);
                let u_det = next_uniform_01(&mut rng);
                let mut cdf = 0.0_f64;
                for i in 0..n {
                    cdf += probs[i];
                    if u_pres < cdf {
                        if u_det < (1.0 - miss_prod[i]) {
                            realized_val = cp.target_discovery_payoffs[i];
                        }
                        break;
                    }
                }
            }
        }
        sum += realized_val;
        sum_sq += realized_val * realized_val;
    }
    let nf = n_samples as f64;
    let mean = sum / nf;
    let var = ((sum_sq - nf * mean * mean) / (nf - 1.0).max(1.0)).max(0.0);
    (mean, det::sqrt(var / nf))
}

/// Optimize sequential drill-target VOI over a Layer-`K1` [`SpatialIntensityGrid`] using:
/// 1. Lazy-CELF submodular optimization over pad/collar/wedge matroid constraints;
/// 2. Bounded-horizon (`1..=3`) adaptive POMDP Bellman rollout (`NS-09` enforced);
/// 3. Seeded `Philox4x32-10` CRN Monte Carlo verification with empirical standard error;
/// 4. Certified Nemhauser–Wolsey `(1 − 1/e)` + Conforti–Cornuéjols curvature & online dual bounds;
/// 5. Manski `A4` sensitivity interval and mandatory `INV-015` UU flip margin (`FMINE-REF-204`).
pub fn optimize_sequential_voi_pomdp(
    problem: &SequentialVoiProblem,
    config: &SequentialVoiConfig,
) -> Result<SequentialVoiCertificate, Refusal> {
    if config.rollout_horizon == 0 || config.rollout_horizon > MAX_ROLLOUT_HORIZON {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "rollout_horizon must lie in 1..={MAX_ROLLOUT_HORIZON}, got {}",
                config.rollout_horizon
            ),
        ));
    }
    if config.crn_mc_samples < 64 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "crn_mc_samples must be >= 64, got {}",
                config.crn_mc_samples
            ),
        ));
    }

    let cp = compile_and_validate(problem)?;
    let celf = run_lazy_celf(&cp, &cp.target_probs);
    let curvature = compute_exact_curvature(&cp);
    let nw_ratio = 1.0 - det::exp(-1.0);
    let cc_ratio = if curvature < 1.0e-12 {
        1.0
    } else {
        (1.0 - det::exp(-curvature)) / curvature
    };
    let online_ub = compute_online_submodular_upper_bound(&cp, &cp.target_probs, &celf);
    let a_posteriori_ratio = if online_ub > 1.0e-15 {
        (celf.total_voi / online_ub).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let min_cost = cp
        .cand_drill_cost
        .iter()
        .copied()
        .fold(f64::INFINITY, f64::min);
    let max_cost = cp.cand_drill_cost.iter().copied().fold(0.0_f64, f64::max);
    let uniform_costs = (max_cost - min_cost).abs() <= 1.0e-12 * max_cost.max(1.0);
    let cardinality_dominates_budget =
        (cp.max_holes as f64) * max_cost <= cp.budget + 1.0e-12 || uniform_costs;
    let has_binding_partition = !cp.max_per_pad.is_empty();
    let certified_ratio = if !cp.has_setup_costs
        && !cp.has_wedge_deps
        && !has_binding_partition
        && cardinality_dominates_budget
    {
        cc_ratio.max(nw_ratio).max(a_posteriori_ratio)
    } else if !cp.has_setup_costs && !cp.has_wedge_deps && cardinality_dominates_budget {
        // Fisher–Nemhauser–Wolsey / Conforti–Cornuéjols matroid guarantee 1/(1 + c) >= 0.5.
        (1.0 / (1.0 + curvature)).max(a_posteriori_ratio)
    } else {
        // Under non-uniform binding budget, fixed setup costs, or wedge precedence, certify the
        // exact instance-specific a-posteriori ratio F(S) / U_online without overclaiming.
        a_posteriori_ratio
    };

    // Bounded-horizon adaptive POMDP rollout (H=1 myopic vs H=config.rollout_horizon).
    let init_belief = PomdpBelief::initial(&cp, &cp.target_probs);
    let mut visited_myopic = 0usize;
    let (myopic_val, _) = bellman_rollout(&cp, &init_belief, 1, 1.0, false, &mut visited_myopic);

    let eff_horizon = config.rollout_horizon.min(cp.max_holes);
    let mut visited_rollout = 0usize;
    let feasible_root = init_belief.feasible_actions(&cp);
    let mut root_q_values: Vec<(f64, usize)> = feasible_root
        .iter()
        .map(|&h| {
            let q = bellman_q_value(
                &cp,
                &init_belief,
                h,
                eff_horizon,
                1.0,
                true,
                &mut visited_rollout,
            );
            (q, h)
        })
        .collect();
    root_q_values.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| cp.cand_hole_ids[a.1].cmp(&cp.cand_hole_ids[b.1]))
    });
    let (adaptive_val, top_hole) = root_q_values
        .first()
        .map_or((0.0, None), |&(q, h)| (q, Some(h)));
    let (runner_up_val, runner_up_hole) = root_q_values
        .get(1)
        .map_or((0.0, None), |&(q, h)| (q, Some(h)));

    // UU flip margin: check both monetary UU penalty and optional detection-haircut stress.
    let raw_gap = (adaptive_val - runner_up_val).max(0.0);
    let mut uu_flip_margin = raw_gap - cp.uu_penalty;
    if cp.uu_haircut > 0.0
        && let (Some(h1), Some(_)) = (top_hole, runner_up_hole)
    {
        let mut v_uu = 0usize;
        let q1_stress = bellman_q_value(
            &cp,
            &init_belief,
            h1,
            eff_horizon,
            1.0 - cp.uu_haircut,
            true,
            &mut v_uu,
        );
        let q2_unhaircut = runner_up_val;
        let haircut_margin = q1_stress - q2_unhaircut;
        if haircut_margin < uu_flip_margin {
            uu_flip_margin = haircut_margin;
        }
    }
    let decision_flips_under_uu =
        top_hole.is_some() && runner_up_hole.is_some() && uu_flip_margin < 0.0;

    // Manski A4 lower/upper VOI bounds on the selected sequence.
    let manski_lo =
        eval_submodular_coverage(&cp, &cp.target_probs_manski_lo, &celf.selected_indices);
    let manski_hi = celf.total_voi.max(manski_lo);

    // Seeded Philox4x32-10 CRN MC verification of selected sequence.
    let (mc_mean, mc_se) = crn_mc_verify_sequence(
        &cp,
        &cp.target_probs,
        &celf.selected_indices,
        config.crn_mc_samples,
        config.seed_root,
    );

    let source_grid_digest = problem.grid.canonical_digest();
    let rec_first = top_hole.map(|h| cp.cand_hole_ids[h].clone());
    let run_first = runner_up_hole.map(|h| cp.cand_hole_ids[h].clone());

    let mut enc = Encoder::new_frame(*b"SVOI", 1);
    enc.put_str(&problem.grid.grid_id);
    enc.put_str(cp.search_mode.as_str());
    enc.put_u64(eff_horizon as u64);
    enc.put_u64(config.seed_root);
    enc.put_fixed(&source_grid_digest.0);
    enc.put_u64(celf.steps.len() as u64);
    for s in &celf.steps {
        enc.put_str(&s.hole_id);
        enc.put_u64(canon_bits(s.incremental_cost_usd_m.value()));
        enc.put_u64(canon_bits(s.marginal_evsi_usd_m.value()));
    }
    enc.put_str(rec_first.as_deref().unwrap_or(""));
    enc.put_u64(canon_bits(celf.total_voi));
    enc.put_u64(canon_bits(adaptive_val));
    enc.put_u64(canon_bits(online_ub));
    enc.put_u64(canon_bits(curvature));
    enc.put_u64(canon_bits(uu_flip_margin));
    enc.put_str(&cp.uu_allowance_id);
    let certificate_digest = blake3_hash(&enc.finish());

    Ok(SequentialVoiCertificate {
        grid_id: problem.grid.grid_id.clone(),
        search_mode: cp.search_mode,
        rollout_horizon: eff_horizon,
        selected_steps: celf.steps,
        recommended_first_hole_id: rec_first,
        runner_up_first_hole_id: run_first,
        celf_expected_voi_usd_m: Qty::new(celf.total_voi),
        myopic_expected_voi_usd_m: Qty::new(myopic_val),
        adaptive_pomdp_voi_usd_m: Qty::new(adaptive_val),
        mc_expected_voi_usd_m: Qty::new(mc_mean),
        mc_std_error_usd_m: Qty::new(mc_se),
        total_cost_usd_m: Qty::new(celf.total_cost),
        celf_marginal_evals: celf.celf_evals,
        naive_greedy_marginal_evals: celf.naive_evals,
        submodular_curvature: Qty::new(curvature),
        nemhauser_wolsey_ratio: Qty::new(nw_ratio),
        certified_approximation_ratio: Qty::new(certified_ratio),
        online_submodular_upper_bound_usd_m: Qty::new(online_ub),
        manski_voi_lower_usd_m: Qty::new(manski_lo),
        manski_voi_upper_usd_m: Qty::new(manski_hi),
        uu_allowance_id: cp.uu_allowance_id,
        uu_flip_margin_usd_m: Qty::new(uu_flip_margin),
        decision_flips_under_uu,
        calibration_status: "uncalibrated",
        evidence_class: EvidenceClass::ModelledUncalibrated,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        geotechnical_signoff: false,
        regulatory_compliance_claim: false,
        source_grid_digest,
        certificate_digest,
    })
}

/// Exhaustive brute-force oracle for small sequential VOI trees (`candidates.len() <= 8`,
/// `max_holes <= 4`), returning BOTH the exact non-adaptive subset optimum (verifying Nemhauser–Wolsey
/// `(1 − 1/e)` and online upper bound) and the exact adaptive POMDP Bellman optimum.
pub fn solve_exact_sequential_voi_tree(
    problem: &SequentialVoiProblem,
) -> Result<ExactSequentialVoiOracle, Refusal> {
    let cp = compile_and_validate(problem)?;
    let m = cp.cand_d.len();
    if m > MAX_EXACT_TREE_CANDIDATES || cp.max_holes > MAX_EXACT_TREE_HORIZON {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "solve_exact_sequential_voi_tree requires candidates <= {MAX_EXACT_TREE_CANDIDATES} and max_holes <= {MAX_EXACT_TREE_HORIZON}, got {m} and {}",
                cp.max_holes
            ),
        ));
    }

    // 1. Exact non-adaptive subset enumeration across all 2^m subsets.
    let mut best_na_val = 0.0_f64;
    let mut best_na_holes: Vec<String> = Vec::new();
    for mask in 1usize..(1usize << m) {
        if (mask.count_ones() as usize) > cp.max_holes {
            continue;
        }
        let mut subset = Vec::new();
        let mut active_pads: BTreeSet<&str> = BTreeSet::new();
        let mut active_parents: BTreeSet<usize> = BTreeSet::new();
        let mut pad_counts: BTreeMap<&str, usize> = BTreeMap::new();
        let mut parent_wedge_counts: BTreeMap<usize, usize> = BTreeMap::new();
        let mut feasible = true;
        for h in 0..m {
            if (mask & (1usize << h)) == 0 {
                continue;
            }
            subset.push(h);
            let pad = cp.cand_pad_ids[h].as_str();
            *pad_counts.entry(pad).or_insert(0) += 1;
            active_pads.insert(pad);
            if !cp.cand_is_wedge[h] {
                active_parents.insert(h);
            }
        }
        // Check pad partition caps and parent-before-wedge activation.
        for (pad, &cnt) in &pad_counts {
            if let Some(&cap) = cp.max_per_pad.get(*pad)
                && cnt > cap
            {
                feasible = false;
                break;
            }
        }
        if !feasible {
            continue;
        }
        for &h in &subset {
            if let Some(p_i) = cp.cand_parent_idx[h] {
                if !active_parents.contains(&p_i) {
                    feasible = false;
                    break;
                }
                let wc = parent_wedge_counts.entry(p_i).or_insert(0);
                *wc += 1;
                if *wc > cp.max_wedges_per_parent {
                    feasible = false;
                    break;
                }
            }
        }
        if !feasible {
            continue;
        }
        // Exact cost of activating subset.
        let mut cost = 0.0_f64;
        let mut paid_pads: BTreeSet<&str> = BTreeSet::new();
        let mut paid_parents: BTreeSet<usize> = BTreeSet::new();
        for &h in &subset {
            cost += cp.cand_drill_cost[h];
            if paid_pads.insert(cp.cand_pad_ids[h].as_str()) {
                cost += cp.cand_pad_setup[h];
            }
            if !cp.cand_is_wedge[h] && paid_parents.insert(h) {
                cost += cp.cand_parent_setup[h];
            }
        }
        if cost > cp.budget + 1.0e-12 {
            continue;
        }
        let val = eval_submodular_coverage(&cp, &cp.target_probs, &subset);
        if val > best_na_val + 1.0e-12 {
            best_na_val = val;
            best_na_holes = subset
                .iter()
                .map(|&h| cp.cand_hole_ids[h].clone())
                .collect();
        }
    }

    // 2. Exact adaptive POMDP Bellman tree over full depth `cp.max_holes` (no beam pruning).
    let init_belief = PomdpBelief::initial(&cp, &cp.target_probs);
    let mut states_evaluated = 0usize;
    let (exact_adaptive_val, first_idx) = bellman_rollout(
        &cp,
        &init_belief,
        cp.max_holes,
        1.0,
        false,
        &mut states_evaluated,
    );

    Ok(ExactSequentialVoiOracle {
        exact_non_adaptive_opt_usd_m: Qty::new(best_na_val),
        exact_non_adaptive_holes: best_na_holes,
        exact_adaptive_pomdp_opt_usd_m: Qty::new(exact_adaptive_val),
        exact_adaptive_first_hole: first_idx.map(|h| cp.cand_hole_ids[h].clone()),
        states_evaluated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmine_explore::posterior_grid::{CrsId, TargetPosteriorCell};

    fn make_test_grid(mode: SearchMode, probs: &[(f64, AbsenceCode)]) -> SpatialIntensityGrid {
        let cells = probs
            .iter()
            .enumerate()
            .map(|(i, &(p, abs))| {
                let (pi_lo, pi_hi) = match abs {
                    AbsenceCode::A0NotLooked | AbsenceCode::A1LookedInsensitive => (0.0, 0.0),
                    AbsenceCode::A2LookedSensitiveNothing => (0.25, 0.25),
                    AbsenceCode::A3FoundSubEconomic => (0.50, 0.50),
                    AbsenceCode::A4EffortSuspectedUnrecorded => (0.10, 0.60),
                };
                TargetPosteriorCell {
                    target_id: format!("T{i}"),
                    cell_index: i,
                    x_m: Qty::new(500_000.0 + (i as f64) * 500.0),
                    y_m: Qty::new(4_500_000.0),
                    cell_area_m2: Qty::new(250_000.0),
                    mode_log_intensity: Qty::new(-12.0),
                    expected_undiscovered_count: Qty::new(-det::ln((1.0 - p).max(1.0e-9))),
                    prior_presence_prob: Qty::new(p),
                    laplace_log_intensity_var: Qty::new(0.25),
                    absence_class: abs,
                    manski_pi_lo: Qty::new(pi_lo),
                    manski_pi_hi: Qty::new(pi_hi),
                    observed_deposits: 0,
                }
            })
            .collect();
        SpatialIntensityGrid {
            grid_id: "TEST-GRID".to_string(),
            crs: CrsId::NGM_UTM11N,
            search_mode: mode,
            digitized_effort_fraction: Qty::new(0.80),
            source_certificate_digest: blake3_hash(b"unit-test"),
            evidence_class: EvidenceClass::ModelledUncalibrated,
            cells,
            off_diagonal_covariances: Vec::new(),
        }
    }

    #[test]
    fn gaussian_conjugate_evsi_mc_matches_closed_form_within_1e_4() {
        let input = GaussianConjugateEvsiInput {
            prior_mean_usd_m: Qty::new(12.0),
            prior_sd_usd_m: Qty::new(8.0),
            noise_sd_usd_m: Qty::new(6.0),
            hurdle_usd_m: Qty::new(10.0),
        };
        let res = evaluate_gaussian_conjugate_evsi(&input, 16_384, 0xE751_2026).expect("evsi");
        // Analytic v = 64 / sqrt(64 + 36) = 6.4; z = 2 / 6.4 = 0.3125.
        assert!((res.preposterior_mean_sd_usd_m.value() - 6.4).abs() <= 1.0e-12);
        assert!(res.evsi_exact_usd_m.value() > 0.0);
        assert!(res.evsi_exact_usd_m.value() < res.evpi_usd_m.value());
        let err = (res.evsi_mc_usd_m.value() - res.evsi_exact_usd_m.value()).abs();
        assert!(
            err <= 1.0e-4,
            "CRN antithetic MC EVSI error {err:.6e} exceeded 1e-4 (exact={}, mc={}, se={})",
            res.evsi_exact_usd_m.value(),
            res.evsi_mc_usd_m.value(),
            res.mc_std_error_usd_m.value()
        );
    }

    #[test]
    fn ns09_cox_dry_hole_never_transfers_mass_while_single_target_renormalizes() {
        let cox_grid = make_test_grid(
            SearchMode::CoxRegional,
            &[
                (0.40, AbsenceCode::A0NotLooked),
                (0.30, AbsenceCode::A1LookedInsensitive),
                (0.20, AbsenceCode::A2LookedSensitiveNothing),
            ],
        );
        let upd = apply_dry_hole_update(&cox_grid, "T0", Qty::new(0.50)).expect("cox update");
        // NS-09 strict check: mass transferred elsewhere is identically 0.0 and distant targets unchanged.
        assert_eq!(upd.mass_transferred_elsewhere.value(), 0.0);
        assert_eq!(
            upd.updated_grid.cells[1].prior_presence_prob.value(),
            cox_grid.cells[1].prior_presence_prob.value()
        );
        assert_eq!(
            upd.updated_grid.cells[2].prior_presence_prob.value(),
            cox_grid.cells[2].prior_presence_prob.value()
        );
        // Target T0 drops to 0.40 * 0.50 / (1 - 0.20) = 0.25 exactly.
        assert!((upd.target_prob_after.value() - 0.25).abs() <= 1.0e-14);

        let st_grid = make_test_grid(
            SearchMode::SingleTarget,
            &[
                (0.40, AbsenceCode::A0NotLooked),
                (0.30, AbsenceCode::A1LookedInsensitive),
                (0.20, AbsenceCode::A2LookedSensitiveNothing),
            ],
        );
        let st_upd = apply_dry_hole_update(&st_grid, "T0", Qty::new(0.50)).expect("st update");
        // SingleTarget transfers (0.30 + 0.20) * (1/0.8 - 1) = 0.125 to T1 & T2.
        assert!((st_upd.mass_transferred_elsewhere.value() - 0.125).abs() <= 1.0e-14);
        assert!(
            (st_upd.updated_grid.cells[1].prior_presence_prob.value() - 0.375).abs() <= 1.0e-14
        );
    }

    #[test]
    fn sequential_voi_refuses_missing_uu_and_invalid_thinning() {
        let grid = make_test_grid(SearchMode::CoxRegional, &[(0.35, AbsenceCode::A0NotLooked)]);
        let targets = vec![TargetEconomicSpec {
            target_id: "T0".to_string(),
            net_value_if_discovered_usd_m: Qty::new(80.0),
            development_option_cost_usd_m: Qty::new(0.0),
        }];
        let cands = vec![SequentialHoleCandidate {
            hole_id: "H0".to_string(),
            pad_id: "PAD-A".to_string(),
            parent_id: String::new(),
            is_wedge: false,
            target_id: "T0".to_string(),
            detection_prob: Qty::new(0.55),
            drill_cost_usd_m: Qty::new(1.5),
            pad_setup_cost_usd_m: Qty::new(0.0),
            parent_setup_cost_usd_m: Qty::new(0.0),
        }];
        let constraints = SequentialMatroidConstraints {
            budget_usd_m: Qty::new(10.0),
            max_holes: 2,
            max_per_pad: BTreeMap::new(),
            max_wedges_per_parent: 2,
        };
        let missing_uu = SequentialVoiProblem {
            grid: grid.clone(),
            targets: targets.clone(),
            candidates: cands.clone(),
            constraints: constraints.clone(),
            uu_allowance: None,
        };
        assert_eq!(
            optimize_sequential_voi_pomdp(&missing_uu, &SequentialVoiConfig::default())
                .unwrap_err()
                .code,
            RefusalCode::UnbudgetedUnknowns204.as_str()
        );

        let mut bad_thinning = cands;
        bad_thinning[0].detection_prob = Qty::new(1.0); // Detection is never 1 -> FMINE-REF-207!
        let bad_prob = SequentialVoiProblem {
            grid,
            targets,
            candidates: bad_thinning,
            constraints,
            uu_allowance: Some(UnknownUnknownAllowance {
                allowance_id: "UU-TEST".to_string(),
                uu_penalty_usd_m: Qty::new(1.0),
                uu_detection_haircut: Qty::new(0.05),
            }),
        };
        assert_eq!(
            optimize_sequential_voi_pomdp(&bad_prob, &SequentialVoiConfig::default())
                .unwrap_err()
                .code,
            RefusalCode::NumericalCertificateFailed207.as_str()
        );
    }

    #[test]
    fn non_uniform_budget_reports_honest_aposteriori_ratio_and_valid_online_bound() {
        let grid = make_test_grid(
            SearchMode::CoxRegional,
            &[
                (0.40, AbsenceCode::A0NotLooked),
                (0.35, AbsenceCode::A1LookedInsensitive),
                (0.30, AbsenceCode::A2LookedSensitiveNothing),
            ],
        );
        let prob = SequentialVoiProblem {
            grid,
            targets: vec![
                TargetEconomicSpec {
                    target_id: "T0".into(),
                    net_value_if_discovered_usd_m: Qty::new(100.0),
                    development_option_cost_usd_m: Qty::new(0.0),
                },
                TargetEconomicSpec {
                    target_id: "T1".into(),
                    net_value_if_discovered_usd_m: Qty::new(80.0),
                    development_option_cost_usd_m: Qty::new(0.0),
                },
                TargetEconomicSpec {
                    target_id: "T2".into(),
                    net_value_if_discovered_usd_m: Qty::new(60.0),
                    development_option_cost_usd_m: Qty::new(0.0),
                },
            ],
            candidates: vec![
                SequentialHoleCandidate {
                    hole_id: "H0".into(),
                    pad_id: "P0".into(),
                    parent_id: String::new(),
                    is_wedge: false,
                    target_id: "T0".into(),
                    detection_prob: Qty::new(0.50),
                    drill_cost_usd_m: Qty::new(4.0),
                    pad_setup_cost_usd_m: Qty::new(0.0),
                    parent_setup_cost_usd_m: Qty::new(0.0),
                },
                SequentialHoleCandidate {
                    hole_id: "H1".into(),
                    pad_id: "P1".into(),
                    parent_id: String::new(),
                    is_wedge: false,
                    target_id: "T1".into(),
                    detection_prob: Qty::new(0.50),
                    drill_cost_usd_m: Qty::new(2.0),
                    pad_setup_cost_usd_m: Qty::new(0.0),
                    parent_setup_cost_usd_m: Qty::new(0.0),
                },
                SequentialHoleCandidate {
                    hole_id: "H2".into(),
                    pad_id: "P2".into(),
                    parent_id: String::new(),
                    is_wedge: false,
                    target_id: "T2".into(),
                    detection_prob: Qty::new(0.50),
                    drill_cost_usd_m: Qty::new(1.5),
                    pad_setup_cost_usd_m: Qty::new(0.0),
                    parent_setup_cost_usd_m: Qty::new(0.0),
                },
            ],
            constraints: SequentialMatroidConstraints {
                budget_usd_m: Qty::new(5.5), // non-uniform budget binds before max_holes=3
                max_holes: 3,
                max_per_pad: BTreeMap::new(),
                max_wedges_per_parent: 1,
            },
            uu_allowance: Some(UnknownUnknownAllowance {
                allowance_id: "UU-NONUNIFORM".into(),
                uu_penalty_usd_m: Qty::new(1.0),
                uu_detection_haircut: Qty::new(0.0),
            }),
        };
        let cert = optimize_sequential_voi_pomdp(&prob, &SequentialVoiConfig::default())
            .expect("non-uniform budget");
        let oracle = solve_exact_sequential_voi_tree(&prob).expect("oracle");
        assert!(
            cert.online_submodular_upper_bound_usd_m.value()
                >= oracle.exact_non_adaptive_opt_usd_m.value() - 1.0e-9
        );
        let expected_aposteriori =
            cert.celf_expected_voi_usd_m.value() / cert.online_submodular_upper_bound_usd_m.value();
        assert!((cert.certified_approximation_ratio.value() - expected_aposteriori).abs() <= 1e-12);
    }

    #[test]
    fn pomdp_refuses_inconsistent_pad_setup_costs_and_evsi_handles_extreme_scale() {
        let grid = make_test_grid(
            SearchMode::CoxRegional,
            &[
                (0.35, AbsenceCode::A0NotLooked),
                (0.40, AbsenceCode::A0NotLooked),
            ],
        );
        let prob = SequentialVoiProblem {
            grid,
            targets: vec![
                TargetEconomicSpec {
                    target_id: "T0".into(),
                    net_value_if_discovered_usd_m: Qty::new(100.0),
                    development_option_cost_usd_m: Qty::new(0.0),
                },
                TargetEconomicSpec {
                    target_id: "T1".into(),
                    net_value_if_discovered_usd_m: Qty::new(100.0),
                    development_option_cost_usd_m: Qty::new(0.0),
                },
            ],
            candidates: vec![
                SequentialHoleCandidate {
                    hole_id: "H0".into(),
                    pad_id: "PAD-SHARED".into(),
                    parent_id: String::new(),
                    is_wedge: false,
                    target_id: "T0".into(),
                    detection_prob: Qty::new(0.50),
                    drill_cost_usd_m: Qty::new(1.0),
                    pad_setup_cost_usd_m: Qty::new(0.5),
                    parent_setup_cost_usd_m: Qty::new(0.0),
                },
                SequentialHoleCandidate {
                    hole_id: "H1".into(),
                    pad_id: "PAD-SHARED".into(),
                    parent_id: String::new(),
                    is_wedge: false,
                    target_id: "T1".into(),
                    detection_prob: Qty::new(0.50),
                    drill_cost_usd_m: Qty::new(1.0),
                    pad_setup_cost_usd_m: Qty::new(2.5), // inconsistent pad mobilization cost!
                    parent_setup_cost_usd_m: Qty::new(0.0),
                },
            ],
            constraints: SequentialMatroidConstraints {
                budget_usd_m: Qty::new(10.0),
                max_holes: 2,
                max_per_pad: BTreeMap::new(),
                max_wedges_per_parent: 1,
            },
            uu_allowance: Some(UnknownUnknownAllowance {
                allowance_id: "UU-PAD".into(),
                uu_penalty_usd_m: Qty::new(1.0),
                uu_detection_haircut: Qty::new(0.0),
            }),
        };
        let err = optimize_sequential_voi_pomdp(&prob, &SequentialVoiConfig::default())
            .expect_err("inconsistent pad setup costs must refuse");
        assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.as_str());

        // Non-wedge collar specifying a different parent_id must refuse fail-closed (FMINE-REF-109).
        let mut bad_parent_flag = prob;
        bad_parent_flag.candidates[1].pad_setup_cost_usd_m = Qty::new(0.5);
        bad_parent_flag.candidates[1].parent_id = "H0".into(); // forgot is_wedge: true!
        let err_pf =
            optimize_sequential_voi_pomdp(&bad_parent_flag, &SequentialVoiConfig::default())
                .expect_err("non-wedge with mismatched parent_id must refuse");
        assert_eq!(err_pf.code, RefusalCode::OutsidePhysicalDomain109.as_str());

        // Extreme small scale (1e-180) must remain finite without s0^2 underflow to NaN.
        let tiny = evaluate_gaussian_conjugate_evsi(
            &GaussianConjugateEvsiInput {
                prior_mean_usd_m: Qty::new(0.0),
                prior_sd_usd_m: Qty::new(1.0e-180),
                noise_sd_usd_m: Qty::new(1.0e-180),
                hurdle_usd_m: Qty::new(0.0),
            },
            64,
            0xE751_0007,
        )
        .expect("tiny-scale EVSI");
        assert!(tiny.evsi_exact_usd_m.value().is_finite());
        assert!(tiny.evsi_exact_usd_m.value() > 0.0);
    }
}
