//! Two-level Pad → Parent-Collar → Wedge-Daughter tree-matroid submodular drill portfolio
//! optimization, exact Lagrangian pad-activation dual upper bound, submodularity spot-check,
//! and small-tree brute-force oracle (`BD-315`, plan §11.5(E), `PO-LODE-13`, `PO-LODE-15`).
//! Determinism: BitwisePortable

use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use fmine_core::codec::Encoder;
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::Qty;

use crate::{
    DetectionProb, DualMultiplier, PosteriorWeight, SubmodularityViolation, ThousandTroyOz, UsdM,
    UsdMillion, UsdPerOz, UsdPerOzUnit, ValueShare,
};

/// Maximum total wedge hole count permitted by [`solve_exact_brute_force`] (`PO-LODE-15` specifies
/// brute-force verification on synthetic pad trees with `<= 20` holes).
pub const MAX_BRUTE_FORCE_HOLES: usize = 20;

/// Partition tag `"PRTS"` (`0x5052_5453`) for deterministic submodularity spot-checks.
const SUBMOD_CHECK_PARTITION: u32 = 0x5052_5453;

/// Number of subgradient bisection iterations for the 1D convex Lagrangian dual $\min_{\lambda \ge 0} L(\lambda)$.
const LAGRANGIAN_BISECTION_ITERS: usize = 64;

/// Physical drilling platform type (`§11.5(E)`, `E657`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PadKind {
    /// Surface drill pad supporting vertical or deep directional mother/daughter fans.
    SurfacePad,
    /// Underground decline development bay (e.g., Fourmile 2026 Bullion Hill decline, `E657`).
    UndergroundDeclineBay,
    /// Underground drift station from existing workings (e.g., 2027 Goldrush MPD, `E657`).
    UndergroundDriftStation,
}

impl PadKind {
    #[must_use]
    const fn tag(self) -> u8 {
        match self {
            Self::SurfacePad => 1,
            Self::UndergroundDeclineBay => 2,
            Self::UndergroundDriftStation => 3,
        }
    }
}

/// Metallurgical ore-feed processing class (`§11.7`, `§15.6`, `E656`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OreFeedClass {
    /// Free-milling oxide feed routed to CIL/heap leach.
    OxideCil,
    /// Single-refractory feed eligible for either roaster OR autoclave (e.g., Fourmile Silicified
    /// structurally controlled zone `FM24-209D`, FACT `E656`). Carries a higher shadow value per oz
    /// whenever roaster capacity binds (§11.7).
    SingleRefractoryRoasterOrAutoclave,
    /// Double-refractory carbonaceous/preg-robbing sulphide feed requiring a roaster (e.g.,
    /// Fourmile Wenban 5/8 contact `FM24-200D`, FACT `E656`).
    DoubleRefractoryRoasterOnly,
}

impl OreFeedClass {
    #[must_use]
    const fn tag(self) -> u8 {
        match self {
            Self::OxideCil => 1,
            Self::SingleRefractoryRoasterOrAutoclave => 2,
            Self::DoubleRefractoryRoasterOnly => 3,
        }
    }
}

/// Net shadow values (`USD/oz`) by metallurgical feed class (`§11.7`, `§15.6`, `E656`).
///
/// Whenever `roaster_binding == true`, `single_refractory_value_per_oz_usd` MUST strictly exceed
/// `double_refractory_value_per_oz_usd` because autoclave-eligible single-refractory ounces avoid
/// displacing roaster-constrained tonnage (§11.7).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProcessingShadowValues {
    pub roaster_binding: bool,
    pub oxide_value_per_oz_usd: Qty<UsdPerOzUnit>,
    pub single_refractory_value_per_oz_usd: Qty<UsdPerOzUnit>,
    pub double_refractory_value_per_oz_usd: Qty<UsdPerOzUnit>,
}

impl ProcessingShadowValues {
    /// Construct validated shadow values using typed [`UsdPerOz`] wrappers (`L-6`).
    pub fn new(
        roaster_binding: bool,
        oxide: UsdPerOz,
        single_refractory: UsdPerOz,
        double_refractory: UsdPerOz,
    ) -> Result<Self, Refusal> {
        let s = Self {
            roaster_binding,
            oxide_value_per_oz_usd: oxide.validate_non_negative()?,
            single_refractory_value_per_oz_usd: single_refractory.validate_non_negative()?,
            double_refractory_value_per_oz_usd: double_refractory.validate_non_negative()?,
        };
        s.validate()?;
        Ok(s)
    }

    /// Validate physical/economic shadow-value invariants (guards against struct-literal bypass).
    pub fn validate(&self) -> Result<(), Refusal> {
        let ox = self.oxide_value_per_oz_usd.value();
        let sr = self.single_refractory_value_per_oz_usd.value();
        let dr = self.double_refractory_value_per_oz_usd.value();
        if !(ox.is_finite()
            && ox >= 0.0
            && sr.is_finite()
            && sr >= 0.0
            && dr.is_finite()
            && dr >= 0.0)
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "ProcessingShadowValues requires finite non-negative USD/oz values",
            ));
        }
        if self.roaster_binding && sr <= dr {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "roaster_binding=true requires single_refractory shadow value ({sr}) > double_refractory ({dr}) per §11.7",
                ),
            ));
        }
        Ok(())
    }

    /// Shadow value in USD/oz for `feed`.
    #[must_use]
    pub const fn value_per_oz(&self, feed: OreFeedClass) -> Qty<UsdPerOzUnit> {
        match feed {
            OreFeedClass::OxideCil => self.oxide_value_per_oz_usd,
            OreFeedClass::SingleRefractoryRoasterOrAutoclave => {
                self.single_refractory_value_per_oz_usd
            }
            OreFeedClass::DoubleRefractoryRoasterOnly => self.double_refractory_value_per_oz_usd,
        }
    }
}

/// Candidate drill hole or directional wedge daughter (`§11.5(E)`, e.g., `FM25-260DW1`).
#[derive(Debug, Clone, PartialEq)]
pub struct WedgeHoleSpec {
    pub hole_id: String,
    /// Incremental drilling cost $c_h > 0$ (`USD M`) once its pad and parent collar are active.
    pub incremental_cost_usd_m: Qty<UsdMillion>,
    /// Per-target detection probabilities $d_{h,k} \in [0, 1)$ (`len == n_targets`).
    /// Detection is NEVER 1 (§11.5(D)).
    pub detection_probs: Vec<Qty<DetectionProb>>,
}

/// Candidate parent collar / mother hole from which directional wedge daughters kick off (§11.5(E)).
///
/// A standalone single drill hole with no daughter wedges is represented cleanly as a
/// `ParentHoleSpec` with `setup_cost_usd_m = 0.0` (or collar setup cost) and 1 `WedgeHoleSpec`.
#[derive(Debug, Clone, PartialEq)]
pub struct ParentHoleSpec {
    pub parent_id: String,
    /// Shared mother-hole / collar setup cost $C_{\text{parent}, w} \ge 0$ (`USD M`).
    pub setup_cost_usd_m: Qty<UsdMillion>,
    /// Optional laminar-matroid cardinality cap on active wedges kicked off this parent (`>= 1`).
    pub max_wedges: Option<usize>,
    pub wedges: Vec<WedgeHoleSpec>,
}

/// Candidate surface drill pad or underground drill bay (`§11.5(E)`, `E657`).
#[derive(Debug, Clone, PartialEq)]
pub struct PadSpec {
    pub pad_id: String,
    pub kind: PadKind,
    /// Earliest calendar year this platform becomes available for drilling (e.g., 2026 vs. 2027).
    pub earliest_year: u16,
    /// Shared pad construction or underground bay/decline setup cost $C_{\text{pad}, p} \ge 0$ (`USD M`).
    pub setup_cost_usd_m: Qty<UsdMillion>,
    /// Optional laminar-matroid cardinality cap on active parent collars on this pad (`>= 1`).
    pub max_parents: Option<usize>,
    pub parents: Vec<ParentHoleSpec>,
}

/// Single potential deposit target realized inside one posterior draw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DepositScenarioTarget {
    /// Target index in `0..n_targets` matching `WedgeHoleSpec::detection_probs`.
    pub target_idx: usize,
    pub ore_feed: OreFeedClass,
    /// Contained gold (or gold-equivalent) endowment in thousands of ounces (`koz >= 0`).
    pub contained_oz_k: Qty<ThousandTroyOz>,
    /// Net attributable/deal-adjusted economic share in `(0, 1]` (§11.5(E) deal terms).
    pub deal_net_share: Qty<ValueShare>,
}

/// One weighted posterior realization of undiscovered deposit targets (`§11.5(E)`).
#[derive(Debug, Clone, PartialEq)]
pub struct PosteriorRealization {
    /// Posterior probability weight (`> 0`; weights across realizations sum to `1.0`).
    pub weight: Qty<PosteriorWeight>,
    pub targets: Vec<DepositScenarioTarget>,
}

/// Complete specification of a two-level Pad/Parent/Wedge drill portfolio optimization problem.
#[derive(Debug, Clone, PartialEq)]
pub struct DrillPortfolioProblem {
    pub n_targets: usize,
    pub shadow_values: ProcessingShadowValues,
    pub pads: Vec<PadSpec>,
    pub realizations: Vec<PosteriorRealization>,
}

impl DrillPortfolioProblem {
    /// Validate all structural, cost, probability, matroid-cap, and posterior-weight invariants.
    pub fn validate(&self) -> Result<(), Refusal> {
        if self.n_targets == 0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "DrillPortfolioProblem requires n_targets >= 1",
            ));
        }
        self.shadow_values.validate()?;
        if self.pads.is_empty() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "DrillPortfolioProblem requires at least one PadSpec",
            ));
        }
        let mut pad_ids = BTreeSet::new();
        let mut parent_ids = BTreeSet::new();
        let mut hole_ids = BTreeSet::new();
        for (p_idx, pad) in self.pads.iter().enumerate() {
            if pad.pad_id.trim().is_empty() {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!("pad[{p_idx}] has empty pad_id"),
                ));
            }
            if !pad_ids.insert(pad.pad_id.as_str()) {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!("duplicate pad_id {:?}", pad.pad_id),
                ));
            }
            let pad_setup = pad.setup_cost_usd_m.value();
            if !pad_setup.is_finite() || pad_setup < 0.0 {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "pad {:?} setup_cost_usd_m must be finite and >= 0, got {pad_setup}",
                        pad.pad_id
                    ),
                ));
            }
            if pad.max_parents == Some(0) {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!("pad {:?} max_parents cannot be Some(0)", pad.pad_id),
                ));
            }
            if pad.parents.is_empty() {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!("pad {:?} must contain at least one parent hole", pad.pad_id),
                ));
            }
            for (w_idx, parent) in pad.parents.iter().enumerate() {
                if parent.parent_id.trim().is_empty() {
                    return Err(Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        format!("pad {:?} parent[{w_idx}] has empty parent_id", pad.pad_id),
                    ));
                }
                if !parent_ids.insert(parent.parent_id.as_str()) {
                    return Err(Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        format!("duplicate parent_id {:?}", parent.parent_id),
                    ));
                }
                let parent_setup = parent.setup_cost_usd_m.value();
                if !parent_setup.is_finite() || parent_setup < 0.0 {
                    return Err(Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        format!(
                            "parent {:?} setup_cost_usd_m must be finite and >= 0, got {parent_setup}",
                            parent.parent_id
                        ),
                    ));
                }
                if parent.max_wedges == Some(0) {
                    return Err(Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        format!("parent {:?} max_wedges cannot be Some(0)", parent.parent_id),
                    ));
                }
                if parent.wedges.is_empty() {
                    return Err(Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        format!(
                            "parent {:?} must contain at least one wedge hole",
                            parent.parent_id
                        ),
                    ));
                }
                for (h_idx, hole) in parent.wedges.iter().enumerate() {
                    if hole.hole_id.trim().is_empty() {
                        return Err(Refusal::new(
                            RefusalCode::OutsidePhysicalDomain109,
                            format!(
                                "parent {:?} wedge[{h_idx}] has empty hole_id",
                                parent.parent_id
                            ),
                        ));
                    }
                    if !hole_ids.insert(hole.hole_id.as_str()) {
                        return Err(Refusal::new(
                            RefusalCode::OutsidePhysicalDomain109,
                            format!("duplicate hole_id {:?}", hole.hole_id),
                        ));
                    }
                    let hole_inc = hole.incremental_cost_usd_m.value();
                    if !hole_inc.is_finite() || hole_inc <= 0.0 {
                        return Err(Refusal::new(
                            RefusalCode::OutsidePhysicalDomain109,
                            format!(
                                "hole {:?} incremental_cost_usd_m must be finite and > 0, got {hole_inc}",
                                hole.hole_id
                            ),
                        ));
                    }
                    if hole.detection_probs.len() != self.n_targets {
                        return Err(Refusal::new(
                            RefusalCode::OutsidePhysicalDomain109,
                            format!(
                                "hole {:?} detection_probs length {} != n_targets {}",
                                hole.hole_id,
                                hole.detection_probs.len(),
                                self.n_targets
                            ),
                        ));
                    }
                    for (t_idx, &dq) in hole.detection_probs.iter().enumerate() {
                        let d = dq.value();
                        if !d.is_finite() || d < 0.0 || d >= 1.0 {
                            return Err(Refusal::new(
                                RefusalCode::OutsidePhysicalDomain109,
                                format!(
                                    "hole {:?} target[{t_idx}] detection prob {d} must lie in [0, 1) (detection is never 1)",
                                    hole.hole_id
                                ),
                            ));
                        }
                    }
                }
            }
        }
        if self.realizations.is_empty() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "DrillPortfolioProblem requires at least one PosteriorRealization",
            ));
        }
        let mut weight_sum = 0.0_f64;
        for (r_idx, r) in self.realizations.iter().enumerate() {
            let rw = r.weight.value();
            if !rw.is_finite() || rw <= 0.0 {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!("realization[{r_idx}] weight must be finite and > 0, got {rw}"),
                ));
            }
            weight_sum += rw;
            for (t_idx, t) in r.targets.iter().enumerate() {
                if t.target_idx >= self.n_targets {
                    return Err(Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        format!(
                            "realization[{r_idx}].targets[{t_idx}].target_idx {} >= n_targets {}",
                            t.target_idx, self.n_targets
                        ),
                    ));
                }
                let oz_k = t.contained_oz_k.value();
                if !oz_k.is_finite() || oz_k < 0.0 {
                    return Err(Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        format!(
                            "realization[{r_idx}].targets[{t_idx}].contained_oz_k must be finite and >= 0"
                        ),
                    ));
                }
                let share = t.deal_net_share.value();
                if !share.is_finite() || share <= 0.0 || share > 1.0 {
                    return Err(Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        format!(
                            "realization[{r_idx}].targets[{t_idx}].deal_net_share must lie in (0, 1], got {share}"
                        ),
                    ));
                }
                let val =
                    oz_k * self.shadow_values.value_per_oz(t.ore_feed).value() * 1.0e-3 * share;
                if !val.is_finite() {
                    return Err(Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        format!("realization[{r_idx}].targets[{t_idx}] dollar value overflowed"),
                    ));
                }
            }
        }
        if (weight_sum - 1.0).abs() > 1.0e-9 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "posterior realization weights must sum to 1.0 (tol 1e-9), got {weight_sum}"
                ),
            ));
        }
        Ok(())
    }

    /// Total number of candidate wedge holes across all pads and parent collars.
    #[must_use]
    pub fn total_holes(&self) -> usize {
        self.pads
            .iter()
            .flat_map(|p| p.parents.iter())
            .map(|w| w.wedges.len())
            .sum()
    }
}

/// Configuration for [`optimize_drill_portfolio`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortfolioOptimizerConfig {
    /// Deterministic Philox seed for submodularity spot-check sampling (`PO-LODE-13`).
    pub seed_root: u64,
    /// Number of random subset pairs $(A \subset B, h \notin B)$ tested in the submodularity spot-check.
    pub submodularity_spot_checks: usize,
}

impl Default for PortfolioOptimizerConfig {
    fn default() -> Self {
        Self {
            seed_root: 0x5052_4F53_5045_4354,
            submodularity_spot_checks: 64,
        }
    }
}

/// Strategy that produced the winning feasible portfolio $\hat{S}$.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortfolioStrategy {
    Empty,
    BundleCostBenefitGreedy,
    BundleGainGreedy,
    BestSingleton,
    BestParentBundle,
    BestPadBundle,
}

impl PortfolioStrategy {
    #[must_use]
    const fn tag(self) -> u8 {
        match self {
            Self::Empty => 0,
            Self::BundleCostBenefitGreedy => 1,
            Self::BundleGainGreedy => 2,
            Self::BestSingleton => 3,
            Self::BestParentBundle => 4,
            Self::BestPadBundle => 5,
        }
    }
}

/// Theoretical approximation regime explicitly stated on [`PortfolioCertificate`] (§11.5(E)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuaranteedRatioRegime {
    /// Zero pad and parent setup costs and no laminar-matroid caps: cost is modular and
    /// `max(cost-benefit greedy, best singleton) >= ((1 - 1/e) / 2) * OPT` (`PO-LODE-15`).
    ModularKnapsackHalfOneMinusInvE,
    /// Positive shared pad/parent setup costs or laminar-matroid caps: cost is submodular; no
    /// constant-factor ratio is claimed, and certification relies on the exact Lagrangian dual
    /// data-dependent upper bound (`PO-LODE-15`).
    FixedChargeDataDependentBoundOnly,
}

impl GuaranteedRatioRegime {
    #[must_use]
    const fn tag(self) -> u8 {
        match self {
            Self::ModularKnapsackHalfOneMinusInvE => 1,
            Self::FixedChargeDataDependentBoundOnly => 2,
        }
    }
}

/// Selected wedge daughter inside an activated parent collar.
#[derive(Debug, Clone, PartialEq)]
pub struct ActivatedWedge {
    pub hole_id: String,
    pub incremental_cost_usd_m: Qty<UsdMillion>,
}

/// Activated parent collar inside an activated pad.
#[derive(Debug, Clone, PartialEq)]
pub struct ActivatedParent {
    pub parent_id: String,
    pub setup_cost_usd_m: Qty<UsdMillion>,
    pub wedges: Vec<ActivatedWedge>,
}

/// Activated pad or underground drill platform in the selected portfolio tree.
#[derive(Debug, Clone, PartialEq)]
pub struct ActivatedPad {
    pub pad_id: String,
    pub kind: PadKind,
    pub earliest_year: u16,
    pub setup_cost_usd_m: Qty<UsdMillion>,
    pub parents: Vec<ActivatedParent>,
}

/// Single recorded step in the marginal-gain trace (`§11.5(E)`, `PO-LODE-13`).
#[derive(Debug, Clone, PartialEq)]
pub struct MarginalGainStep {
    pub step_index: usize,
    pub added_hole_ids: Vec<String>,
    pub incremental_cost_usd_m: Qty<UsdMillion>,
    pub marginal_gain_usd_m: Qty<UsdMillion>,
    pub cumulative_cost_usd_m: Qty<UsdMillion>,
    pub cumulative_value_usd_m: Qty<UsdMillion>,
}

/// Verifiable drill-portfolio optimization certificate (`BD-315`, §11.5(E), `PO-LODE-13`, `PO-LODE-15`).
#[derive(Debug, Clone, PartialEq)]
pub struct PortfolioCertificate {
    pub strategy_selected: PortfolioStrategy,
    pub guaranteed_ratio_regime: GuaranteedRatioRegime,
    pub budget_usd_m: Qty<UsdMillion>,
    pub total_cost_usd_m: Qty<UsdMillion>,
    pub pad_setup_cost_usd_m: Qty<UsdMillion>,
    pub parent_setup_cost_usd_m: Qty<UsdMillion>,
    pub wedge_incremental_cost_usd_m: Qty<UsdMillion>,
    pub expected_value_usd_m: Qty<UsdMillion>,
    /// Decomposition of expected value $F(\hat{S})$ by metallurgical ore feed class (§11.7).
    pub expected_value_by_feed: BTreeMap<OreFeedClass, Qty<UsdMillion>>,
    pub activation_tree: Vec<ActivatedPad>,
    pub marginal_gain_trace: Vec<MarginalGainStep>,
    /// Optimal Lagrange multiplier $\lambda^* \ge 0$ minimizing the tree-knapsack dual $L(\lambda)$.
    pub lagrangian_dual_lambda: Qty<DualMultiplier>,
    /// Sound data-dependent global upper bound on the optimum (`upper_bound_usd_m >= OPT >= F(S_hat)`).
    pub upper_bound_usd_m: Qty<UsdMillion>,
    pub optimality_gap_usd_m: Qty<UsdMillion>,
    pub optimality_gap_ratio: Qty<ValueShare>,
    pub submodularity_checks_run: usize,
    pub submodularity_max_violation: Qty<SubmodularityViolation>,
    pub submodularity_verified: bool,
    pub certificate_digest: Digest32,
}

impl PortfolioCertificate {
    /// All selected wedge hole IDs in canonical tree order.
    #[must_use]
    pub fn selected_hole_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        for pad in &self.activation_tree {
            for parent in &pad.parents {
                for wedge in &parent.wedges {
                    ids.push(wedge.hole_id.clone());
                }
            }
        }
        ids
    }

    /// All activated pad IDs in canonical tree order.
    #[must_use]
    pub fn activated_pad_ids(&self) -> Vec<String> {
        self.activation_tree
            .iter()
            .map(|p| p.pad_id.clone())
            .collect()
    }

    /// Expected value attributable to `feed` (`0.0` if absent).
    #[must_use]
    pub fn value_for_feed(&self, feed: OreFeedClass) -> Qty<UsdMillion> {
        self.expected_value_by_feed
            .get(&feed)
            .copied()
            .unwrap_or(Qty::new(0.0))
    }
}

/// Exact brute-force optimum on small synthetic pad trees (`<= 20` holes, `PO-LODE-15`).
#[derive(Debug, Clone, PartialEq)]
pub struct ExactPortfolioOptimum {
    pub optimal_value_usd_m: Qty<UsdMillion>,
    pub optimal_cost_usd_m: Qty<UsdMillion>,
    pub optimal_hole_ids: Vec<String>,
    pub feasible_subsets_evaluated: u64,
}

// ---------------------------------------------------------------------------
// Internal compiled representation & exact evaluator
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct CompiledTarget {
    target_idx: usize,
    ore_feed: OreFeedClass,
    weighted_value_usd_m: f64,
}

#[derive(Debug, Clone)]
struct CompiledHole {
    pad_idx: usize,
    parent_idx: usize,
    hole_id: String,
    incremental_cost: f64,
    detection_probs: Vec<f64>,
}

#[derive(Debug, Clone)]
struct CompiledParent {
    pad_idx: usize,
    parent_id: String,
    setup_cost: f64,
    max_wedges: Option<usize>,
    hole_indices: Vec<usize>,
}

#[derive(Debug, Clone)]
struct CompiledPad {
    pad_id: String,
    kind: PadKind,
    earliest_year: u16,
    setup_cost: f64,
    max_parents: Option<usize>,
    parent_indices: Vec<usize>,
}

struct CompiledProblem {
    pads: Vec<CompiledPad>,
    parents: Vec<CompiledParent>,
    holes: Vec<CompiledHole>,
    targets: Vec<CompiledTarget>,
    is_pure_modular_knapsack: bool,
}

impl CompiledProblem {
    fn compile(problem: &DrillPortfolioProblem) -> Result<Self, Refusal> {
        problem.validate()?;
        let mut pads = Vec::with_capacity(problem.pads.len());
        let mut parents = Vec::new();
        let mut holes = Vec::new();
        let mut is_pure_modular = true;

        for (p_idx, pad) in problem.pads.iter().enumerate() {
            if pad.setup_cost_usd_m.value() > 0.0 || pad.max_parents.is_some() {
                is_pure_modular = false;
            }
            let mut p_parent_indices = Vec::with_capacity(pad.parents.len());
            for parent in &pad.parents {
                if parent.setup_cost_usd_m.value() > 0.0 || parent.max_wedges.is_some() {
                    is_pure_modular = false;
                }
                let w_idx = parents.len();
                p_parent_indices.push(w_idx);
                let mut w_hole_indices = Vec::with_capacity(parent.wedges.len());
                for hole in &parent.wedges {
                    let h_idx = holes.len();
                    w_hole_indices.push(h_idx);
                    holes.push(CompiledHole {
                        pad_idx: p_idx,
                        parent_idx: w_idx,
                        hole_id: hole.hole_id.clone(),
                        incremental_cost: hole.incremental_cost_usd_m.value(),
                        detection_probs: hole.detection_probs.iter().map(|q| q.value()).collect(),
                    });
                }
                parents.push(CompiledParent {
                    pad_idx: p_idx,
                    parent_id: parent.parent_id.clone(),
                    setup_cost: parent.setup_cost_usd_m.value(),
                    max_wedges: parent.max_wedges,
                    hole_indices: w_hole_indices,
                });
            }
            pads.push(CompiledPad {
                pad_id: pad.pad_id.clone(),
                kind: pad.kind,
                earliest_year: pad.earliest_year,
                setup_cost: pad.setup_cost_usd_m.value(),
                max_parents: pad.max_parents,
                parent_indices: p_parent_indices,
            });
        }

        let mut max_possible_cost = 0.0_f64;
        for pad in &pads {
            max_possible_cost += pad.setup_cost;
        }
        for parent in &parents {
            max_possible_cost += parent.setup_cost;
        }
        for hole in &holes {
            max_possible_cost += hole.incremental_cost;
        }
        if !max_possible_cost.is_finite() {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "sum of drill portfolio pad/parent/wedge costs overflowed f64",
            ));
        }

        let mut targets = Vec::new();
        let mut max_possible_value = 0.0_f64;
        for r in &problem.realizations {
            for t in &r.targets {
                let dollar_val = t.contained_oz_k.value()
                    * problem.shadow_values.value_per_oz(t.ore_feed).value()
                    * 1.0e-3
                    * t.deal_net_share.value();
                let w_val = r.weight.value() * dollar_val;
                max_possible_value += w_val;
                targets.push(CompiledTarget {
                    target_idx: t.target_idx,
                    ore_feed: t.ore_feed,
                    weighted_value_usd_m: w_val,
                });
            }
        }
        if !max_possible_value.is_finite() {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "sum of drill portfolio weighted target values overflowed f64",
            ));
        }

        Ok(Self {
            pads,
            parents,
            holes,
            targets,
            is_pure_modular_knapsack: is_pure_modular,
        })
    }

    fn initial_survival(&self) -> Vec<f64> {
        vec![1.0_f64; self.targets.len()]
    }

    /// Exact marginal gain $\delta_h(S)$ of adding `hole_idx` given current target survival vector.
    #[inline]
    fn marginal_gain(&self, survival: &[f64], hole_idx: usize) -> f64 {
        let probs = &self.holes[hole_idx].detection_probs;
        let mut gain = 0.0_f64;
        for (i, t) in self.targets.iter().enumerate() {
            let d = probs[t.target_idx];
            if d > 0.0 {
                gain += t.weighted_value_usd_m * survival[i] * d;
            }
        }
        gain
    }

    /// Apply `hole_idx` to `survival` in place, returning the exact marginal gain achieved.
    #[inline]
    fn apply_hole(&self, survival: &mut [f64], hole_idx: usize) -> f64 {
        let probs = &self.holes[hole_idx].detection_probs;
        let mut gain = 0.0_f64;
        for (i, t) in self.targets.iter().enumerate() {
            let d = probs[t.target_idx];
            if d > 0.0 {
                let s = survival[i];
                gain += t.weighted_value_usd_m * s * d;
                survival[i] = s * (1.0 - d);
            }
        }
        gain
    }

    /// Recompute exact objective value $F(S)$ and per-feed decomposition from a hole-index slice.
    fn evaluate_exact(&self, selected: &[usize]) -> (f64, BTreeMap<OreFeedClass, f64>, Vec<f64>) {
        let mut survival = self.initial_survival();
        for &h in selected {
            let probs = &self.holes[h].detection_probs;
            for (i, t) in self.targets.iter().enumerate() {
                let d = probs[t.target_idx];
                if d > 0.0 {
                    survival[i] *= 1.0 - d;
                }
            }
        }
        let mut total = 0.0_f64;
        let mut by_feed: BTreeMap<OreFeedClass, f64> = BTreeMap::new();
        for (i, t) in self.targets.iter().enumerate() {
            let contrib = t.weighted_value_usd_m * (1.0 - survival[i]);
            total += contrib;
            *by_feed.entry(t.ore_feed).or_insert(0.0) += contrib;
        }
        (total, by_feed, survival)
    }

    /// Exact cost decomposition `(total, pad_setup, parent_setup, wedge_inc)` and matroid-cap check.
    fn cost_and_valid(&self, selected: &[usize]) -> (f64, f64, f64, f64, bool) {
        let mut pad_active = vec![false; self.pads.len()];
        let mut parent_active = vec![false; self.parents.len()];
        let mut pad_parent_counts = vec![0usize; self.pads.len()];
        let mut parent_wedge_counts = vec![0usize; self.parents.len()];
        let mut wedge_cost = 0.0_f64;

        for &h in selected {
            let hole = &self.holes[h];
            wedge_cost += hole.incremental_cost;
            parent_wedge_counts[hole.parent_idx] += 1;
            if !parent_active[hole.parent_idx] {
                parent_active[hole.parent_idx] = true;
                pad_parent_counts[hole.pad_idx] += 1;
            }
            pad_active[hole.pad_idx] = true;
        }

        let mut valid = true;
        let mut pad_cost = 0.0_f64;
        for (p_idx, pad) in self.pads.iter().enumerate() {
            if pad_active[p_idx] {
                pad_cost += pad.setup_cost;
                if let Some(cap) = pad.max_parents
                    && pad_parent_counts[p_idx] > cap
                {
                    valid = false;
                }
            }
        }
        let mut parent_cost = 0.0_f64;
        for (w_idx, parent) in self.parents.iter().enumerate() {
            if parent_active[w_idx] {
                parent_cost += parent.setup_cost;
                if let Some(cap) = parent.max_wedges
                    && parent_wedge_counts[w_idx] > cap
                {
                    valid = false;
                }
            }
        }
        let total = pad_cost + parent_cost + wedge_cost;
        (total, pad_cost, parent_cost, wedge_cost, valid)
    }

    fn build_activation_tree(&self, selected: &[usize]) -> Vec<ActivatedPad> {
        let sel_set: BTreeSet<usize> = selected.iter().copied().collect();
        let mut tree = Vec::new();
        for pad in &self.pads {
            let mut active_parents = Vec::new();
            for &w_idx in &pad.parent_indices {
                let parent = &self.parents[w_idx];
                let mut active_wedges = Vec::new();
                for &h_idx in &parent.hole_indices {
                    if sel_set.contains(&h_idx) {
                        let hole = &self.holes[h_idx];
                        active_wedges.push(ActivatedWedge {
                            hole_id: hole.hole_id.clone(),
                            incremental_cost_usd_m: Qty::new(hole.incremental_cost),
                        });
                    }
                }
                if !active_wedges.is_empty() {
                    active_parents.push(ActivatedParent {
                        parent_id: parent.parent_id.clone(),
                        setup_cost_usd_m: Qty::new(parent.setup_cost),
                        wedges: active_wedges,
                    });
                }
            }
            if !active_parents.is_empty() {
                tree.push(ActivatedPad {
                    pad_id: pad.pad_id.clone(),
                    kind: pad.kind,
                    earliest_year: pad.earliest_year,
                    setup_cost_usd_m: Qty::new(pad.setup_cost),
                    parents: active_parents,
                });
            }
        }
        tree
    }
}

/// Total-ordered `f64` wrapper for deterministic `BinaryHeap` CELF priority queues.
#[derive(Debug, Clone, Copy)]
struct OrdF64(f64);

impl PartialEq for OrdF64 {
    fn eq(&self, other: &Self) -> bool {
        self.0.total_cmp(&other.0) == Ordering::Equal
    }
}

impl Eq for OrdF64 {}

impl PartialOrd for OrdF64 {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for OrdF64 {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

/// Ranking rule used by both outer bundle greedy and inner CELF fan selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RankMode {
    /// Rank bundles by marginal gain per incremental dollar ($\Delta F / \Delta \text{cost}$).
    GainPerCost,
    /// Rank bundles by absolute marginal gain ($\Delta F$).
    AbsoluteGain,
}

#[derive(Debug, Clone)]
struct CandidateBundle {
    holes: Vec<usize>,
    inc_cost: f64,
    gain: f64,
    score: f64,
}

impl CandidateBundle {
    fn is_better_than(&self, other: &Self) -> bool {
        match self.score.total_cmp(&other.score) {
            Ordering::Greater => true,
            Ordering::Less => false,
            Ordering::Equal => match self.gain.total_cmp(&other.gain) {
                Ordering::Greater => true,
                Ordering::Less => false,
                Ordering::Equal => match self.inc_cost.total_cmp(&other.inc_cost) {
                    Ordering::Less => true,
                    Ordering::Greater => false,
                    Ordering::Equal => self.holes < other.holes,
                },
            },
        }
    }
}

/// Inner lazy greedy (CELF) over unselected wedges of a single parent `w_idx` under remaining
/// budget `rem_budget` (which must already cover `parent.setup_cost` if `include_parent_setup`).
fn best_parent_celf_bundle(
    compiled: &CompiledProblem,
    base_survival: &[f64],
    already_selected: &[bool],
    w_idx: usize,
    rem_budget: f64,
    include_parent_setup: bool,
    mode: RankMode,
) -> Option<CandidateBundle> {
    let parent = &compiled.parents[w_idx];
    let setup = if include_parent_setup {
        parent.setup_cost
    } else {
        0.0
    };
    if setup > rem_budget {
        return None;
    }
    let wedge_cap = parent.max_wedges.unwrap_or(parent.hole_indices.len());
    let mut existing_in_parent = 0usize;
    let mut heap: BinaryHeap<(OrdF64, Reverse<usize>, usize)> = BinaryHeap::new();

    for &h_idx in &parent.hole_indices {
        if already_selected[h_idx] {
            existing_in_parent += 1;
            continue;
        }
        let c = compiled.holes[h_idx].incremental_cost;
        if setup + c <= rem_budget {
            let g = compiled.marginal_gain(base_survival, h_idx);
            let key = match mode {
                RankMode::GainPerCost => g / c,
                RankMode::AbsoluteGain => g,
            };
            heap.push((OrdF64(key), Reverse(h_idx), 0));
        }
    }
    if existing_in_parent >= wedge_cap || heap.is_empty() {
        return None;
    }

    let mut surv = base_survival.to_vec();
    let mut chosen = Vec::new();
    let mut cum_cost = setup;
    let mut cum_gain = 0.0_f64;
    let mut step = 0usize;
    let mut best: Option<CandidateBundle> = None;

    // Also evaluate every single feasible wedge under this parent directly so a tiny high-ratio
    // wedge cannot crowd out a larger high-value wedge inside tight parent budgets.
    for &h_idx in &parent.hole_indices {
        if already_selected[h_idx] {
            continue;
        }
        let c = compiled.holes[h_idx].incremental_cost;
        let single_cost = setup + c;
        if single_cost > rem_budget {
            continue;
        }
        let g = compiled.marginal_gain(base_survival, h_idx);
        if g <= 0.0 {
            continue;
        }
        let score = match mode {
            RankMode::GainPerCost => g / single_cost,
            RankMode::AbsoluteGain => g,
        };
        let cand = CandidateBundle {
            holes: vec![h_idx],
            inc_cost: single_cost,
            gain: g,
            score,
        };
        if best.as_ref().is_none_or(|b| cand.is_better_than(b)) {
            best = Some(cand);
        }
    }

    while existing_in_parent + chosen.len() < wedge_cap {
        let Some((_, Reverse(h_idx), evaluated_at)) = heap.pop() else {
            break;
        };
        let c = compiled.holes[h_idx].incremental_cost;
        if cum_cost + c > rem_budget {
            continue;
        }
        if evaluated_at == step {
            let g_check = compiled.marginal_gain(&surv, h_idx);
            if g_check <= 0.0 {
                // Max-heap + submodularity: no remaining hole in this parent can yield positive gain.
                break;
            }
            let g = compiled.apply_hole(&mut surv, h_idx);
            chosen.push(h_idx);
            cum_cost += c;
            cum_gain += g;
            step += 1;

            let score = match mode {
                RankMode::GainPerCost => cum_gain / cum_cost,
                RankMode::AbsoluteGain => cum_gain,
            };
            let cand = CandidateBundle {
                holes: chosen.clone(),
                inc_cost: cum_cost,
                gain: cum_gain,
                score,
            };
            if best.as_ref().is_none_or(|b| cand.is_better_than(b)) {
                best = Some(cand);
            }
        } else {
            let g = compiled.marginal_gain(&surv, h_idx);
            let key = match mode {
                RankMode::GainPerCost => g / c,
                RankMode::AbsoluteGain => g,
            };
            heap.push((OrdF64(key), Reverse(h_idx), step));
        }
    }
    best
}

/// Inner bundle greedy over all parents and wedges of a single unopened pad `p_idx`, returning the
/// best feasible non-empty prefix that amortizes `pad.setup_cost`.
fn best_pad_bundle(
    compiled: &CompiledProblem,
    base_survival: &[f64],
    already_selected: &[bool],
    p_idx: usize,
    rem_budget: f64,
    mode: RankMode,
) -> Option<CandidateBundle> {
    let pad = &compiled.pads[p_idx];
    if pad.setup_cost > rem_budget {
        return None;
    }
    let parent_cap = pad.max_parents.unwrap_or(pad.parent_indices.len());
    let mut surv = base_survival.to_vec();
    let mut local_selected = already_selected.to_vec();
    let mut parent_opened = vec![false; compiled.parents.len()];
    let mut active_parent_count = 0usize;
    let mut chosen = Vec::new();
    let mut cum_cost = pad.setup_cost;
    let mut cum_gain = 0.0_f64;
    let mut best_prefix: Option<CandidateBundle> = None;

    loop {
        let inner_rem = rem_budget - cum_cost;
        if inner_rem <= 0.0 {
            break;
        }
        let mut next_step: Option<(usize, CandidateBundle)> = None;

        // Option A: add one more wedge to an already-open parent on this pad.
        for &w_idx in &pad.parent_indices {
            if !parent_opened[w_idx] {
                continue;
            }
            let parent = &compiled.parents[w_idx];
            let used_wedges = parent
                .hole_indices
                .iter()
                .filter(|&&h| local_selected[h])
                .count();
            if parent.max_wedges.is_some_and(|cap| used_wedges >= cap) {
                continue;
            }
            for &h_idx in &parent.hole_indices {
                if local_selected[h_idx] {
                    continue;
                }
                let c = compiled.holes[h_idx].incremental_cost;
                if c > inner_rem {
                    continue;
                }
                let g = compiled.marginal_gain(&surv, h_idx);
                if g <= 0.0 {
                    continue;
                }
                let score = match mode {
                    RankMode::GainPerCost => g / c,
                    RankMode::AbsoluteGain => g,
                };
                let cand = CandidateBundle {
                    holes: vec![h_idx],
                    inc_cost: c,
                    gain: g,
                    score,
                };
                if next_step
                    .as_ref()
                    .is_none_or(|(_, b)| cand.is_better_than(b))
                {
                    next_step = Some((w_idx, cand));
                }
            }
        }

        // Option B: open a new parent collar on this pad via inner CELF.
        if active_parent_count < parent_cap {
            for &w_idx in &pad.parent_indices {
                if parent_opened[w_idx] {
                    continue;
                }
                if let Some(cand) = best_parent_celf_bundle(
                    compiled,
                    &surv,
                    &local_selected,
                    w_idx,
                    inner_rem,
                    true,
                    mode,
                ) && next_step
                    .as_ref()
                    .is_none_or(|(_, b)| cand.is_better_than(b))
                {
                    next_step = Some((w_idx, cand));
                }
            }
        }

        let Some((w_idx, step_bundle)) = next_step else {
            break;
        };
        if !parent_opened[w_idx] {
            parent_opened[w_idx] = true;
            active_parent_count += 1;
        }
        let mut step_gain = 0.0_f64;
        for &h_idx in &step_bundle.holes {
            local_selected[h_idx] = true;
            chosen.push(h_idx);
            step_gain += compiled.apply_hole(&mut surv, h_idx);
        }
        cum_cost += step_bundle.inc_cost;
        cum_gain += step_gain;

        let prefix_score = match mode {
            RankMode::GainPerCost => cum_gain / cum_cost,
            RankMode::AbsoluteGain => cum_gain,
        };
        let prefix = CandidateBundle {
            holes: chosen.clone(),
            inc_cost: cum_cost,
            gain: cum_gain,
            score: prefix_score,
        };
        if best_prefix
            .as_ref()
            .is_none_or(|b| prefix.is_better_than(b))
        {
            best_prefix = Some(prefix);
        }
    }

    best_prefix
}

#[derive(Debug, Clone)]
struct CandidatePortfolio {
    strategy: PortfolioStrategy,
    holes: Vec<usize>,
    trace: Vec<MarginalGainStep>,
    total_cost: f64,
    value: f64,
}

impl CandidatePortfolio {
    fn is_better_than(&self, other: &Self) -> bool {
        match self.value.total_cmp(&other.value) {
            Ordering::Greater => true,
            Ordering::Less => false,
            Ordering::Equal => match self.total_cost.total_cmp(&other.total_cost) {
                Ordering::Less => true,
                Ordering::Greater => false,
                Ordering::Equal => self.holes < other.holes,
            },
        }
    }
}

/// Returns true iff appending `added` to `existing` respects all laminar-matroid caps and exact
/// `cost_and_valid <= budget` (preventing 1-ULP floating-point drift from either breaking the
/// outer greedy loop prematurely or producing an infeasible portfolio).
fn addition_is_exact_feasible(
    compiled: &CompiledProblem,
    existing: &[usize],
    added: &[usize],
    budget: f64,
) -> bool {
    let mut trial = Vec::with_capacity(existing.len() + added.len());
    trial.extend_from_slice(existing);
    trial.extend_from_slice(added);
    let (trial_cost, _, _, _, trial_valid) = compiled.cost_and_valid(&trial);
    trial_valid && trial_cost <= budget
}

/// Run outer bundle greedy across pads, parents, and already-open holes.
fn run_bundle_greedy(
    compiled: &CompiledProblem,
    budget: f64,
    mode: RankMode,
    strategy: PortfolioStrategy,
) -> CandidatePortfolio {
    let mut surv = compiled.initial_survival();
    let mut selected_flags = vec![false; compiled.holes.len()];
    let mut pad_opened = vec![false; compiled.pads.len()];
    let mut pad_active_parents = vec![0usize; compiled.pads.len()];
    let mut parent_opened = vec![false; compiled.parents.len()];
    let mut parent_active_wedges = vec![0usize; compiled.parents.len()];
    let mut chosen_holes = Vec::new();
    let mut trace = Vec::new();
    let mut cum_cost = 0.0_f64;
    let mut cum_value = 0.0_f64;

    loop {
        let rem_budget = budget - cum_cost;
        if rem_budget <= 0.0 {
            break;
        }
        let mut best_cand: Option<CandidateBundle> = None;

        // 1. Single unselected wedges on already-open parents.
        for (w_idx, parent) in compiled.parents.iter().enumerate() {
            if !parent_opened[w_idx] {
                continue;
            }
            if parent
                .max_wedges
                .is_some_and(|cap| parent_active_wedges[w_idx] >= cap)
            {
                continue;
            }
            for &h_idx in &parent.hole_indices {
                if selected_flags[h_idx] {
                    continue;
                }
                let c = compiled.holes[h_idx].incremental_cost;
                if c > rem_budget {
                    continue;
                }
                if !addition_is_exact_feasible(compiled, &chosen_holes, &[h_idx], budget) {
                    continue;
                }
                let g = compiled.marginal_gain(&surv, h_idx);
                if g <= 0.0 {
                    continue;
                }
                let score = match mode {
                    RankMode::GainPerCost => g / c,
                    RankMode::AbsoluteGain => g,
                };
                let cand = CandidateBundle {
                    holes: vec![h_idx],
                    inc_cost: c,
                    gain: g,
                    score,
                };
                if best_cand.as_ref().is_none_or(|b| cand.is_better_than(b)) {
                    best_cand = Some(cand);
                }
            }
        }

        // 2. Unopened parent fans on already-open pads (via inner CELF).
        for (p_idx, pad) in compiled.pads.iter().enumerate() {
            if !pad_opened[p_idx] {
                continue;
            }
            if pad
                .max_parents
                .is_some_and(|cap| pad_active_parents[p_idx] >= cap)
            {
                continue;
            }
            for &w_idx in &pad.parent_indices {
                if parent_opened[w_idx] {
                    continue;
                }
                if let Some(cand) = best_parent_celf_bundle(
                    compiled,
                    &surv,
                    &selected_flags,
                    w_idx,
                    rem_budget,
                    true,
                    mode,
                ) && addition_is_exact_feasible(compiled, &chosen_holes, &cand.holes, budget)
                    && best_cand.as_ref().is_none_or(|b| cand.is_better_than(b))
                {
                    best_cand = Some(cand);
                }
            }
        }

        // 3. Unopened pads with their best inner multi-parent/wedge fan bundle.
        for (p_idx, &is_open) in pad_opened.iter().enumerate() {
            if is_open {
                continue;
            }
            if let Some(cand) =
                best_pad_bundle(compiled, &surv, &selected_flags, p_idx, rem_budget, mode)
                && addition_is_exact_feasible(compiled, &chosen_holes, &cand.holes, budget)
                && best_cand.as_ref().is_none_or(|b| cand.is_better_than(b))
            {
                best_cand = Some(cand);
            }
        }

        let Some(chosen_bundle) = best_cand else {
            break;
        };
        let mut added_ids = Vec::with_capacity(chosen_bundle.holes.len());
        let mut actual_inc_cost = 0.0_f64;
        let mut actual_gain = 0.0_f64;
        for &h_idx in &chosen_bundle.holes {
            let hole = &compiled.holes[h_idx];
            if !pad_opened[hole.pad_idx] {
                pad_opened[hole.pad_idx] = true;
                actual_inc_cost += compiled.pads[hole.pad_idx].setup_cost;
            }
            if !parent_opened[hole.parent_idx] {
                parent_opened[hole.parent_idx] = true;
                pad_active_parents[hole.pad_idx] += 1;
                actual_inc_cost += compiled.parents[hole.parent_idx].setup_cost;
            }
            selected_flags[h_idx] = true;
            parent_active_wedges[hole.parent_idx] += 1;
            actual_inc_cost += hole.incremental_cost;
            actual_gain += compiled.apply_hole(&mut surv, h_idx);
            chosen_holes.push(h_idx);
            added_ids.push(hole.hole_id.clone());
        }
        cum_cost += actual_inc_cost;
        cum_value += actual_gain;
        trace.push(MarginalGainStep {
            step_index: trace.len(),
            added_hole_ids: added_ids,
            incremental_cost_usd_m: Qty::new(actual_inc_cost),
            marginal_gain_usd_m: Qty::new(actual_gain),
            cumulative_cost_usd_m: Qty::new(cum_cost),
            cumulative_value_usd_m: Qty::new(cum_value),
        });
    }

    let (exact_val, _, _) = compiled.evaluate_exact(&chosen_holes);
    let (exact_cost, _, _, _, _) = compiled.cost_and_valid(&chosen_holes);
    CandidatePortfolio {
        strategy,
        holes: chosen_holes,
        trace,
        total_cost: exact_cost,
        value: exact_val,
    }
}

/// Best single feasible hole fallback (guarantees `(1 - 1/e)/2` ratio when setup costs are 0).
fn best_singleton_candidate(compiled: &CompiledProblem, budget: f64) -> Option<CandidatePortfolio> {
    let surv = compiled.initial_survival();
    let mut best: Option<CandidatePortfolio> = None;
    for (h_idx, hole) in compiled.holes.iter().enumerate() {
        let total_cost = compiled.pads[hole.pad_idx].setup_cost
            + compiled.parents[hole.parent_idx].setup_cost
            + hole.incremental_cost;
        if total_cost > budget {
            continue;
        }
        let gain = compiled.marginal_gain(&surv, h_idx);
        if gain <= 0.0 {
            continue;
        }
        let cand = CandidatePortfolio {
            strategy: PortfolioStrategy::BestSingleton,
            holes: vec![h_idx],
            trace: vec![MarginalGainStep {
                step_index: 0,
                added_hole_ids: vec![hole.hole_id.clone()],
                incremental_cost_usd_m: Qty::new(total_cost),
                marginal_gain_usd_m: Qty::new(gain),
                cumulative_cost_usd_m: Qty::new(total_cost),
                cumulative_value_usd_m: Qty::new(gain),
            }],
            total_cost,
            value: gain,
        };
        if best.as_ref().is_none_or(|b| cand.is_better_than(b)) {
            best = Some(cand);
        }
    }
    best
}

/// Best single parent-collar fan fallback starting from empty set within `budget`.
fn best_single_parent_candidate(
    compiled: &CompiledProblem,
    budget: f64,
) -> Option<CandidatePortfolio> {
    let surv = compiled.initial_survival();
    let empty_flags = vec![false; compiled.holes.len()];
    let mut best: Option<CandidatePortfolio> = None;
    for (w_idx, parent) in compiled.parents.iter().enumerate() {
        let pad_setup = compiled.pads[parent.pad_idx].setup_cost;
        if pad_setup > budget {
            continue;
        }
        let rem = budget - pad_setup;
        for &mode in &[RankMode::GainPerCost, RankMode::AbsoluteGain] {
            if let Some(bundle) =
                best_parent_celf_bundle(compiled, &surv, &empty_flags, w_idx, rem, true, mode)
            {
                let (val, _, _) = compiled.evaluate_exact(&bundle.holes);
                let (cost, _, _, _, valid) = compiled.cost_and_valid(&bundle.holes);
                if !valid || cost > budget {
                    continue;
                }
                let hole_ids = bundle
                    .holes
                    .iter()
                    .map(|&h| compiled.holes[h].hole_id.clone())
                    .collect();
                let cand = CandidatePortfolio {
                    strategy: PortfolioStrategy::BestParentBundle,
                    holes: bundle.holes,
                    trace: vec![MarginalGainStep {
                        step_index: 0,
                        added_hole_ids: hole_ids,
                        incremental_cost_usd_m: Qty::new(cost),
                        marginal_gain_usd_m: Qty::new(val),
                        cumulative_cost_usd_m: Qty::new(cost),
                        cumulative_value_usd_m: Qty::new(val),
                    }],
                    total_cost: cost,
                    value: val,
                };
                if best.as_ref().is_none_or(|b| cand.is_better_than(b)) {
                    best = Some(cand);
                }
            }
        }
    }
    best
}

/// Best single pad fan fallback starting from empty set within `budget` (§11.5(E)).
fn best_single_pad_candidate(
    compiled: &CompiledProblem,
    budget: f64,
) -> Option<CandidatePortfolio> {
    let surv = compiled.initial_survival();
    let empty_flags = vec![false; compiled.holes.len()];
    let mut best: Option<CandidatePortfolio> = None;
    for p_idx in 0..compiled.pads.len() {
        for &mode in &[RankMode::GainPerCost, RankMode::AbsoluteGain] {
            if let Some(bundle) =
                best_pad_bundle(compiled, &surv, &empty_flags, p_idx, budget, mode)
            {
                let (val, _, _) = compiled.evaluate_exact(&bundle.holes);
                let (cost, _, _, _, valid) = compiled.cost_and_valid(&bundle.holes);
                if !valid || cost > budget {
                    continue;
                }
                let hole_ids = bundle
                    .holes
                    .iter()
                    .map(|&h| compiled.holes[h].hole_id.clone())
                    .collect();
                let cand = CandidatePortfolio {
                    strategy: PortfolioStrategy::BestPadBundle,
                    holes: bundle.holes,
                    trace: vec![MarginalGainStep {
                        step_index: 0,
                        added_hole_ids: hole_ids,
                        incremental_cost_usd_m: Qty::new(cost),
                        marginal_gain_usd_m: Qty::new(val),
                        cumulative_cost_usd_m: Qty::new(cost),
                        cumulative_value_usd_m: Qty::new(val),
                    }],
                    total_cost: cost,
                    value: val,
                };
                if best.as_ref().is_none_or(|b| cand.is_better_than(b)) {
                    best = Some(cand);
                }
            }
        }
    }
    best
}

// ---------------------------------------------------------------------------
// Exact Lagrangian pad-activation dual upper bound (PO-LODE-15)
// ---------------------------------------------------------------------------

/// Evaluate the exact Lagrangian dual function
/// $L(\lambda) = \lambda B + \sum_{p} \max(0, -\lambda C_{\text{pad},p} + \sum_{w \in p}^{\le m_p} \max(0, -\lambda C_{\text{parent},w} + \sum_{h \in w}^{\le k_w} \max(0, \delta_h - \lambda c_h)))$
/// and return `(L(lambda), cost(T*(lambda)))` where `B - cost(T*(lambda))` is an exact subgradient.
fn eval_lagrangian_dual(
    compiled: &CompiledProblem,
    deltas: &[f64],
    budget: f64,
    lambda: f64,
) -> (f64, f64) {
    let mut total_pad_net = 0.0_f64;
    let mut total_active_cost = 0.0_f64;

    for pad in &compiled.pads {
        let mut parent_cands: Vec<(f64, f64)> = Vec::with_capacity(pad.parent_indices.len());
        for &w_idx in &pad.parent_indices {
            let parent = &compiled.parents[w_idx];
            let mut wedge_cands: Vec<(f64, f64)> = Vec::with_capacity(parent.hole_indices.len());
            for &h_idx in &parent.hole_indices {
                let c = compiled.holes[h_idx].incremental_cost;
                let net_h = deltas[h_idx] - lambda * c;
                if net_h > 0.0 {
                    wedge_cands.push((net_h, c));
                }
            }
            if let Some(cap) = parent.max_wedges
                && wedge_cands.len() > cap
            {
                wedge_cands.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.total_cmp(&b.1)));
                wedge_cands.truncate(cap);
            }
            let sum_w_net: f64 = wedge_cands.iter().map(|x| x.0).sum();
            let sum_w_cost: f64 = wedge_cands.iter().map(|x| x.1).sum();
            let net_w = sum_w_net - lambda * parent.setup_cost;
            if net_w > 0.0 {
                parent_cands.push((net_w, parent.setup_cost + sum_w_cost));
            }
        }
        if let Some(cap) = pad.max_parents
            && parent_cands.len() > cap
        {
            parent_cands.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.total_cmp(&b.1)));
            parent_cands.truncate(cap);
        }
        let sum_p_net: f64 = parent_cands.iter().map(|x| x.0).sum();
        let sum_p_cost: f64 = parent_cands.iter().map(|x| x.1).sum();
        let net_p = sum_p_net - lambda * pad.setup_cost;
        if net_p > 0.0 {
            total_pad_net += net_p;
            total_active_cost += pad.setup_cost + sum_p_cost;
        }
    }

    (lambda * budget + total_pad_net, total_active_cost)
}

/// Minimize the 1D convex piecewise-linear Lagrangian dual $L(\lambda)$ over $\lambda \ge 0$ via
/// exact subgradient bisection on `[0, lambda_max]`, returning `(best_lambda, min_L)`.
///
/// Every evaluated $\lambda \ge 0$ yields a mathematically valid global upper bound on the
/// fixed-charge tree-knapsack maximization problem $\max \{ \sum_{h \in T} \delta_h : T \text{ feasible} \}$.
fn minimize_lagrangian_dual(
    compiled: &CompiledProblem,
    deltas: &[f64],
    budget: f64,
) -> Result<(f64, f64), Refusal> {
    let (l0, cost0) = eval_lagrangian_dual(compiled, deltas, budget, 0.0);
    if !l0.is_finite() {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "Lagrangian dual L(0) became non-finite",
        ));
    }
    if l0 == 0.0 {
        return Ok((0.0, 0.0));
    }
    // If the unconstrained maximizer at lambda=0 already fits inside budget, lambda*=0 is exact.
    if cost0 <= budget {
        return Ok((0.0, l0));
    }

    // Tightest finite upper bracket on lambda*:
    // - For lambda >= max_h (delta_h / c_h), every hole has net <= 0 so U_p(lambda) = 0.
    // - Whenever budget > 0, L(lambda) >= lambda * budget > L(0) for all lambda > L(0) / budget,
    //   so lambda* MUST lie in [0, min(ratio_max, L(0) / budget)], guaranteeing lambda * budget <= L(0) < inf.
    let mut ratio_max = 0.0_f64;
    let mut ratio_finite = true;
    for (h_idx, &d) in deltas.iter().enumerate() {
        if d > 0.0 {
            let ratio = d / compiled.holes[h_idx].incremental_cost;
            if !ratio.is_finite() {
                ratio_finite = false;
                break;
            }
            if ratio > ratio_max {
                ratio_max = ratio;
            }
        }
    }
    let lambda_hi = if budget > 0.0 {
        let convex_hi = l0 / budget;
        if ratio_finite && ratio_max > 0.0 {
            if convex_hi.is_finite() {
                ratio_max.min(convex_hi)
            } else {
                ratio_max
            }
        } else if convex_hi.is_finite() {
            convex_hi
        } else {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "Lagrangian dual upper bracket overflowed f64",
            ));
        }
    } else if ratio_finite {
        ratio_max
    } else {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "Lagrangian dual lambda_max overflowed f64 at zero budget",
        ));
    };
    if lambda_hi == 0.0 {
        return Ok((0.0, l0));
    }

    let (l_hi, _) = eval_lagrangian_dual(compiled, deltas, budget, lambda_hi);
    let (mut best_lambda, mut best_val) = if l_hi.is_finite() && l_hi < l0 {
        (lambda_hi, l_hi)
    } else {
        (0.0, l0)
    };

    let mut lo = 0.0_f64;
    let mut hi = lambda_hi;
    for _ in 0..LAGRANGIAN_BISECTION_ITERS {
        let mid = 0.5 * (lo + hi);
        if mid == lo || mid == hi {
            break;
        }
        let (l_mid, cost_mid) = eval_lagrangian_dual(compiled, deltas, budget, mid);
        if l_mid.is_finite() && l_mid < best_val {
            best_val = l_mid;
            best_lambda = mid;
        }
        // Exact subgradient is g(mid) = budget - cost_mid.
        if cost_mid > budget {
            lo = mid;
        } else if cost_mid < budget {
            hi = mid;
        } else {
            break;
        }
    }
    Ok((best_lambda, best_val))
}

/// Deterministic Philox submodularity spot-check verifying diminishing marginal returns
/// $\delta_h(B) \le \delta_h(A)$ across nested subsets $A \subset B$ and holes $h \notin B$
/// (`§11.5(E)`, `PO-LODE-13`).
fn run_submodularity_spot_check(
    compiled: &CompiledProblem,
    seed_root: u64,
    n_checks: usize,
) -> (usize, f64, bool) {
    let m = compiled.holes.len();
    if m < 2 || n_checks == 0 {
        return (0, 0.0, true);
    }
    let mut rng = PhiloxStream::new(RngKey {
        seed_root,
        partition: SUBMOD_CHECK_PARTITION,
        domain: 0,
        var_group: 0,
        realization: 0,
        brick: 0,
    });

    let mut max_violation = 0.0_f64;
    let mut passed = true;
    for _ in 0..n_checks {
        let h = (rng.next_u64() as usize) % m;
        let mut set_a = Vec::new();
        let mut set_b = Vec::new();
        for idx in 0..m {
            if idx == h {
                continue;
            }
            let r = rng.next_u64() % 3;
            match r {
                0 => {
                    set_a.push(idx);
                    set_b.push(idx);
                }
                1 => {
                    set_b.push(idx);
                }
                _ => {}
            }
        }
        if set_a.len() == set_b.len() {
            // Ensure B is strictly larger than A: expand B if possible, else shrink A.
            let mut expanded = false;
            for idx in 0..m {
                if idx != h && !set_b.contains(&idx) {
                    set_b.push(idx);
                    expanded = true;
                    break;
                }
            }
            if !expanded {
                let _ = set_a.pop();
            }
        }
        let (_, _, surv_a) = compiled.evaluate_exact(&set_a);
        let (_, _, surv_b) = compiled.evaluate_exact(&set_b);
        let delta_a = compiled.marginal_gain(&surv_a, h);
        let delta_b = compiled.marginal_gain(&surv_b, h);
        let violation = (delta_b - delta_a).max(0.0);
        if violation > max_violation {
            max_violation = violation;
        }
        if violation > 1.0e-12 * (1.0 + delta_a.abs()) {
            passed = false;
        }
    }
    (n_checks, max_violation, passed)
}

#[inline]
fn canon_f64_bits(v: f64) -> u64 {
    if v == 0.0 {
        0.0_f64.to_bits()
    } else {
        v.to_bits()
    }
}

/// Optimize a two-level Pad/Parent/Wedge drill portfolio under a hard capital budget `budget`
/// (`BD-315`, plan §11.5(E), `PO-LODE-13`, `PO-LODE-15`).
///
/// Evaluates cost-benefit bundle greedy (with inner CELF), gain-greedy bundle selection, and
/// best-singleton / best-parent / best-pad fallbacks, then computes a provably sound data-dependent
/// global upper bound via the exact Lagrangian pad-activation dual relaxation (`PO-LODE-15`).
pub fn optimize_drill_portfolio(
    problem: &DrillPortfolioProblem,
    budget: UsdM,
    config: &PortfolioOptimizerConfig,
) -> Result<PortfolioCertificate, Refusal> {
    let b = budget.validate_non_negative()?.value();
    if config.submodularity_spot_checks == 0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "PortfolioOptimizerConfig requires submodularity_spot_checks >= 1 (PO-LODE-13)",
        ));
    }
    let compiled = CompiledProblem::compile(problem)?;

    let regime = if compiled.is_pure_modular_knapsack {
        GuaranteedRatioRegime::ModularKnapsackHalfOneMinusInvE
    } else {
        GuaranteedRatioRegime::FixedChargeDataDependentBoundOnly
    };

    // Evaluate all candidate feasible strategies and pick the highest-value portfolio.
    let mut best = CandidatePortfolio {
        strategy: PortfolioStrategy::Empty,
        holes: Vec::new(),
        trace: Vec::new(),
        total_cost: 0.0,
        value: 0.0,
    };

    if b > 0.0 {
        let cb_greedy = run_bundle_greedy(
            &compiled,
            b,
            RankMode::GainPerCost,
            PortfolioStrategy::BundleCostBenefitGreedy,
        );
        if cb_greedy.is_better_than(&best) {
            best = cb_greedy;
        }

        let gain_greedy = run_bundle_greedy(
            &compiled,
            b,
            RankMode::AbsoluteGain,
            PortfolioStrategy::BundleGainGreedy,
        );
        if gain_greedy.is_better_than(&best) {
            best = gain_greedy;
        }

        if let Some(singleton) = best_singleton_candidate(&compiled, b)
            && singleton.is_better_than(&best)
        {
            best = singleton;
        }
        if let Some(parent_bundle) = best_single_parent_candidate(&compiled, b)
            && parent_bundle.is_better_than(&best)
        {
            best = parent_bundle;
        }
        if let Some(pad_bundle) = best_single_pad_candidate(&compiled, b)
            && pad_bundle.is_better_than(&best)
        {
            best = pad_bundle;
        }
    }

    let (expected_value, expected_value_by_feed, surv_hat) = compiled.evaluate_exact(&best.holes);
    let (total_cost, pad_setup_cost, parent_setup_cost, wedge_inc_cost, valid) =
        compiled.cost_and_valid(&best.holes);
    if !valid || total_cost > b {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            format!(
                "selected drill portfolio violated feasibility (valid={valid}, cost={total_cost}, budget={b})"
            ),
        ));
    }
    let activation_tree = compiled.build_activation_tree(&best.holes);

    // Compute exact Lagrangian dual upper bound at BOTH S_hat and empty set, taking the tighter
    // mathematically valid upper bound:
    //   OPT <= F(S_hat) + min_{lambda >= 0} L(deltas(S_hat), lambda)
    //   OPT <= min_{lambda >= 0} L(deltas(empty), lambda)
    let mut deltas_hat = Vec::with_capacity(compiled.holes.len());
    let sel_set: BTreeSet<usize> = best.holes.iter().copied().collect();
    for h_idx in 0..compiled.holes.len() {
        if sel_set.contains(&h_idx) {
            deltas_hat.push(0.0);
        } else {
            deltas_hat.push(compiled.marginal_gain(&surv_hat, h_idx));
        }
    }
    let (lambda_hat, dual_hat) = minimize_lagrangian_dual(&compiled, &deltas_hat, b)?;
    let bound_from_hat = expected_value + dual_hat;

    let surv_empty = compiled.initial_survival();
    let deltas_empty: Vec<f64> = (0..compiled.holes.len())
        .map(|h| compiled.marginal_gain(&surv_empty, h))
        .collect();
    let (lambda_empty, bound_from_empty) = minimize_lagrangian_dual(&compiled, &deltas_empty, b)?;

    let (dual_lambda, raw_upper_bound) = if bound_from_empty < bound_from_hat {
        (lambda_empty, bound_from_empty)
    } else {
        (lambda_hat, bound_from_hat)
    };
    if !raw_upper_bound.is_finite() {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "Lagrangian dual upper bound overflowed to non-finite value",
        ));
    }
    let roundoff_tol = 1.0e-12 * (1.0 + expected_value.abs());
    if raw_upper_bound + roundoff_tol < expected_value {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            format!(
                "Lagrangian dual upper bound ({raw_upper_bound}) fell strictly below F(S_hat) ({expected_value})"
            ),
        ));
    }
    let upper_bound = raw_upper_bound.max(expected_value);
    let gap = (upper_bound - expected_value).max(0.0);
    let gap_ratio = if upper_bound > 0.0 {
        gap / upper_bound
    } else {
        0.0
    };

    let (submod_checks, submod_max_viol, submod_ok) = run_submodularity_spot_check(
        &compiled,
        config.seed_root,
        config.submodularity_spot_checks,
    );
    if !submod_ok {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            format!(
                "submodularity spot-check violated diminishing returns (max_violation={submod_max_viol:.3e})"
            ),
        ));
    }

    // Canonical PRTC v1 certificate digest committing every field deterministically.
    let mut enc = Encoder::new_frame(*b"PRTC", 1);
    enc.put_u8(best.strategy.tag());
    enc.put_u8(regime.tag());
    enc.put_u64(canon_f64_bits(b));
    enc.put_u64(canon_f64_bits(total_cost));
    enc.put_u64(canon_f64_bits(pad_setup_cost));
    enc.put_u64(canon_f64_bits(parent_setup_cost));
    enc.put_u64(canon_f64_bits(wedge_inc_cost));
    enc.put_u64(canon_f64_bits(expected_value));
    enc.put_u64(expected_value_by_feed.len() as u64);
    for (&feed, &val) in &expected_value_by_feed {
        enc.put_u8(feed.tag());
        enc.put_u64(canon_f64_bits(val));
    }
    enc.put_u64(activation_tree.len() as u64);
    for pad in &activation_tree {
        enc.put_str(&pad.pad_id);
        enc.put_u8(pad.kind.tag());
        enc.put_u16(pad.earliest_year);
        enc.put_u64(canon_f64_bits(pad.setup_cost_usd_m.value()));
        enc.put_u64(pad.parents.len() as u64);
        for parent in &pad.parents {
            enc.put_str(&parent.parent_id);
            enc.put_u64(canon_f64_bits(parent.setup_cost_usd_m.value()));
            enc.put_u64(parent.wedges.len() as u64);
            for wedge in &parent.wedges {
                enc.put_str(&wedge.hole_id);
                enc.put_u64(canon_f64_bits(wedge.incremental_cost_usd_m.value()));
            }
        }
    }
    enc.put_u64(best.trace.len() as u64);
    for step in &best.trace {
        enc.put_u64(step.step_index as u64);
        enc.put_u64(step.added_hole_ids.len() as u64);
        for id in &step.added_hole_ids {
            enc.put_str(id);
        }
        enc.put_u64(canon_f64_bits(step.incremental_cost_usd_m.value()));
        enc.put_u64(canon_f64_bits(step.marginal_gain_usd_m.value()));
        enc.put_u64(canon_f64_bits(step.cumulative_cost_usd_m.value()));
        enc.put_u64(canon_f64_bits(step.cumulative_value_usd_m.value()));
    }
    enc.put_u64(canon_f64_bits(dual_lambda));
    enc.put_u64(canon_f64_bits(upper_bound));
    enc.put_u64(canon_f64_bits(gap));
    enc.put_u64(canon_f64_bits(gap_ratio));
    enc.put_u64(submod_checks as u64);
    enc.put_u64(canon_f64_bits(submod_max_viol));
    enc.put_u8(u8::from(submod_ok));
    let certificate_digest = blake3_hash(&enc.finish());

    let expected_value_by_feed = expected_value_by_feed
        .into_iter()
        .map(|(k, v)| (k, Qty::new(v)))
        .collect();

    Ok(PortfolioCertificate {
        strategy_selected: best.strategy,
        guaranteed_ratio_regime: regime,
        budget_usd_m: Qty::new(b),
        total_cost_usd_m: Qty::new(total_cost),
        pad_setup_cost_usd_m: Qty::new(pad_setup_cost),
        parent_setup_cost_usd_m: Qty::new(parent_setup_cost),
        wedge_incremental_cost_usd_m: Qty::new(wedge_inc_cost),
        expected_value_usd_m: Qty::new(expected_value),
        expected_value_by_feed,
        activation_tree,
        marginal_gain_trace: best.trace,
        lagrangian_dual_lambda: Qty::new(dual_lambda),
        upper_bound_usd_m: Qty::new(upper_bound),
        optimality_gap_usd_m: Qty::new(gap),
        optimality_gap_ratio: Qty::new(gap_ratio),
        submodularity_checks_run: submod_checks,
        submodularity_max_violation: Qty::new(submod_max_viol),
        submodularity_verified: submod_ok,
        certificate_digest,
    })
}

/// Exhaustive exact brute-force oracle for small synthetic pad trees (`<= 20` holes) discharging
/// `PO-LODE-15` (`F(S_hat) <= OPT <= upper_bound_usd_m`).
pub fn solve_exact_brute_force(
    problem: &DrillPortfolioProblem,
    budget: UsdM,
) -> Result<ExactPortfolioOptimum, Refusal> {
    let b = budget.validate_non_negative()?.value();
    let compiled = CompiledProblem::compile(problem)?;
    let n_holes = compiled.holes.len();
    if n_holes > MAX_BRUTE_FORCE_HOLES {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "solve_exact_brute_force supports at most {MAX_BRUTE_FORCE_HOLES} holes, got {n_holes}"
            ),
        ));
    }

    let total_masks = 1u64 << n_holes;
    let mut best_val = 0.0_f64;
    let mut best_cost = 0.0_f64;
    let mut best_holes: Vec<usize> = Vec::new();
    let mut feasible_count = 0u64;
    let mut scratch = Vec::with_capacity(n_holes);

    for mask in 0..total_masks {
        scratch.clear();
        for h in 0..n_holes {
            if (mask >> h) & 1 == 1 {
                scratch.push(h);
            }
        }
        let (cost, _, _, _, valid) = compiled.cost_and_valid(&scratch);
        if !valid || cost > b {
            continue;
        }
        feasible_count += 1;
        let (val, _, _) = compiled.evaluate_exact(&scratch);
        let better = match val.total_cmp(&best_val) {
            Ordering::Greater => true,
            Ordering::Less => false,
            Ordering::Equal => match cost.total_cmp(&best_cost) {
                Ordering::Less => true,
                Ordering::Greater => false,
                Ordering::Equal => scratch < best_holes,
            },
        };
        if better {
            best_val = val;
            best_cost = cost;
            best_holes.clone_from(&scratch);
        }
    }

    let optimal_hole_ids = best_holes
        .iter()
        .map(|&h| compiled.holes[h].hole_id.clone())
        .collect();

    Ok(ExactPortfolioOptimum {
        optimal_value_usd_m: Qty::new(best_val),
        optimal_cost_usd_m: Qty::new(best_cost),
        optimal_hole_ids,
        feasible_subsets_evaluated: feasible_count,
    })
}
