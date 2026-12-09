//! Refractory blend windows, fixed-point cut-offs with `R(g)`, deleterious-attribute dilution,
//! Carlin Roaster/Autoclave campaign mode-switching, Four Corners affine `(Au, As)` recovery,
//! second-order Jensen curvature correction, Pueblo Viejo Dynamic `Direct POX` vs. `Flotation + POX`
//! route split with Table 15-4/15-8 quartic sulfur costs, and inter-complex haulage/shadow-toll
//! arcs (`BD-306`, `BD-319`, plan §15.6).
//! Determinism: BitwisePortable (exact rational `Rat` LP and polynomial algebra; `fmine_core::det`
//! transcendentals only for the Goldstrike exponential curvature curve; canonical `BTreeMap`
//! iteration and BLAKE3 digests).

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use fmine_core::cert::InputDigest;
use fmine_core::codec::Encoder;
use fmine_core::det;
use fmine_core::hash::{blake3_hash, sha256};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_numerics::exact_feas::{LinearMaximumError, Rat, maximize_nonnegative};
use fmine_units::Qty;

/// Unit marker for metallurgical recovery fraction in `[0, 1]` at the mean grade (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoveryFraction;

/// Unit marker for recovered metal per tonne (`g * R(g)`) and its Jensen correction (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoveredMetalPerTonne;

/// Unit marker for second derivative `f''(g)` of recovered metal with respect to feed grade (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MetalCurvature;

const ZERO: Rat = Rat::from_integer(0);
const ONE: Rat = Rat::from_integer(1);

/// Maximum parcels admitted in one refractory or POX-split exact LP solve.
pub const MAX_REFRACTORY_PARCELS: usize = 32;
/// Maximum assays admitted in one two-sided refractory blend window (`Carlin Table 13-8` uses 5).
pub const MAX_REFRACTORY_ASSAYS: usize = 16;
/// Maximum periods admitted in one multi-period autoclave campaign mode-switching DP.
pub const MAX_CAMPAIGN_PERIODS: usize = 24;
/// Maximum arcs admitted in one inter-complex haulage and tolling solve.
pub const MAX_INTER_COMPLEX_ARCS: usize = 64;
/// Role prefix used to bind [`BlendWindowForm`] inside a `FMT-PCERT-1` `PlanCertificate`'s `inputs`.
pub const BLEND_WINDOW_FORM_ROLE_PREFIX: &str = "blend_window_form:";

fn domain(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, detail)
}

fn unit_refusal(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::UndeclaredUnitBasisOrTz107, detail)
}

fn not_observable(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::NotObservable202, detail)
}

fn numerical(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::NumericalCertificateFailed207, detail)
}

fn rat(num: i128, den: i128) -> Result<Rat, Refusal> {
    Rat::new(num, den).map_err(|_| numerical("exact rational construction overflow"))
}

fn r_add(a: Rat, b: Rat) -> Result<Rat, Refusal> {
    a.checked_add(b)
        .map_err(|_| numerical("exact rational addition overflow"))
}

fn r_sub(a: Rat, b: Rat) -> Result<Rat, Refusal> {
    a.checked_sub(b)
        .map_err(|_| numerical("exact rational subtraction overflow"))
}

fn r_mul(a: Rat, b: Rat) -> Result<Rat, Refusal> {
    a.checked_mul(b)
        .map_err(|_| numerical("exact rational multiplication overflow"))
}

fn r_div(a: Rat, b: Rat) -> Result<Rat, Refusal> {
    a.checked_div(b)
        .map_err(|_| numerical("exact rational division by zero or overflow"))
}

fn r_neg(a: Rat) -> Result<Rat, Refusal> {
    a.checked_neg()
        .map_err(|_| numerical("exact rational negation overflow"))
}

fn r_cmp(a: Rat, b: Rat) -> Result<Ordering, Refusal> {
    a.checked_cmp(b)
        .map_err(|_| numerical("exact rational comparison overflow"))
}

fn enc_rat(enc: &mut Encoder, value: Rat) {
    enc.put_bytes(&value.num().to_le_bytes());
    enc.put_bytes(&value.den().to_le_bytes());
}

fn fmt_rat(value: Rat) -> String {
    if value.den() == 1 {
        format!("{}", value.num())
    } else {
        format!("{}/{}", value.num(), value.den())
    }
}

fn is_valid_id(s: &str) -> bool {
    !s.trim().is_empty() && s.trim() == s && s.len() <= 128 && !s.chars().any(char::is_control)
}

// ============================================================================
// BD-306: Registered Blend Window Forms & PlanCertificate Binding
// ============================================================================

/// Registered representation of feed blend windows recorded on a `PlanCertificate` (`BD-306`, §15.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlendWindowForm {
    /// Linearised per-block penalty/credit inside pit optimisation (e.g. Turquoise Ridge CO3 `E180`).
    PerBlockPenalty,
    /// Hard per-period / annual schedule blend caps enforced during scheduling.
    ScheduleCap,
    /// Pit optimisation uses linearised penalties while scheduling enforces hard period blend caps.
    HybridPenaltyAndScheduleCap,
}

impl BlendWindowForm {
    /// Stable wire/certificate identifier for this registered blend form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PerBlockPenalty => "per_block_penalty",
            Self::ScheduleCap => "schedule_cap",
            Self::HybridPenaltyAndScheduleCap => "hybrid_penalty_and_schedule_cap",
        }
    }

    /// Parse a canonical identifier back into [`BlendWindowForm`].
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "per_block_penalty" => Some(Self::PerBlockPenalty),
            "schedule_cap" => Some(Self::ScheduleCap),
            "hybrid_penalty_and_schedule_cap" => Some(Self::HybridPenaltyAndScheduleCap),
            _ => None,
        }
    }

    /// Build a canonical [`InputDigest`] sealing this blend form (and optional rule label) inside
    /// `PlanCertificate.inputs` without breaking `FMT-PCERT-1` v1 wire compatibility (`BD-306`).
    #[must_use]
    pub fn to_input_digest(self, rule_id: &str) -> InputDigest {
        let locator = if rule_id.trim().is_empty() {
            self.as_str().to_string()
        } else {
            rule_id.trim().to_string()
        };
        let mut enc = Encoder::new_frame(*b"BLDF", 1);
        enc.put_str(self.as_str());
        enc.put_str(&locator);
        InputDigest {
            role: format!("{BLEND_WINDOW_FORM_ROLE_PREFIX}{}", self.as_str()),
            locator,
            sha256: sha256(&enc.finish()),
        }
    }
}

/// Linearised per-block chemistry penalty / credit rule for pit optimisation (`BD-306`, `E180`).
///
/// Outside `[credit_threshold_pct, penalty_threshold_pct]`:
/// - `assay > penalty_threshold_pct`: cost `penalty_rate_per_pct * (assay - penalty_threshold_pct)`
/// - `assay < credit_threshold_pct`: credit `credit_rate_per_pct * (credit_threshold_pct - assay)`
/// - inside the deadband: `0` net adjustment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PerBlockPenaltyRule {
    pub rule_id: String,
    pub assay_name: String,
    /// Lower threshold below which a reagent credit applies (e.g. `3.7%` CO3 at Turquoise Ridge).
    pub credit_threshold_pct: Rat,
    /// Upper threshold above which a reagent penalty applies (e.g. `4.3%` CO3 at Turquoise Ridge).
    pub penalty_threshold_pct: Rat,
    /// Penalty cost (`>= 0`) per percentage point above `penalty_threshold_pct`, in currency/dry tonne.
    pub penalty_rate_per_pct: Rat,
    /// Reagent credit (`>= 0`) per percentage point below `credit_threshold_pct`, in currency/dry tonne.
    pub credit_rate_per_pct: Rat,
}

impl PerBlockPenaltyRule {
    /// Turquoise Ridge Sage autoclave CO3 linearised pit-optimisation rule (`FACT E180`, plan §15.6):
    /// acid cost when `CO3 > 4.3%`, acid credit when `CO3 < 3.7%`, neutral `[3.7%, 4.3%]`.
    pub fn turquoise_ridge_e180_co3(
        penalty_rate_per_pct: Rat,
        credit_rate_per_pct: Rat,
    ) -> Result<Self, Refusal> {
        let rule = Self {
            rule_id: "trug.sage.co3.e180@v1".to_string(),
            assay_name: "CO3_pct".to_string(),
            credit_threshold_pct: rat(37, 10)?,
            penalty_threshold_pct: rat(43, 10)?,
            penalty_rate_per_pct,
            credit_rate_per_pct,
        };
        rule.validate()?;
        Ok(rule)
    }

    /// Validate rule thresholds and rates.
    pub fn validate(&self) -> Result<(), Refusal> {
        if !is_valid_id(&self.rule_id) || !is_valid_id(&self.assay_name) {
            return Err(domain("blend penalty rule_id and assay_name must be valid"));
        }
        if self.credit_threshold_pct.signum() < 0
            || self.penalty_threshold_pct.signum() < 0
            || self.penalty_rate_per_pct.signum() < 0
            || self.credit_rate_per_pct.signum() < 0
            || r_cmp(self.credit_threshold_pct, self.penalty_threshold_pct)?.is_gt()
        {
            return Err(domain(
                "blend penalty requires 0 <= credit_threshold <= penalty_threshold and nonnegative rates",
            ));
        }
        Ok(())
    }
}

/// Evaluation of a per-block blend penalty/credit rule on one block assay (`BD-306`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockPenaltyOutcome {
    pub rule_id: String,
    pub assay_name: String,
    pub assay_value: Rat,
    /// Net cost adjustment per dry tonne (`> 0` acid cost, `< 0` acid credit, `0` inside neutral band).
    pub net_cost_per_dry_tonne: Rat,
    pub form: BlendWindowForm,
}

/// Evaluate a linearised per-block blend penalty/credit rule (`BD-306`, `E180`).
pub fn evaluate_block_blend_penalty(
    rule: &PerBlockPenaltyRule,
    assays: &BTreeMap<String, Rat>,
) -> Result<BlockPenaltyOutcome, Refusal> {
    rule.validate()?;
    let &assay = assays.get(&rule.assay_name).ok_or_else(|| {
        not_observable(format!(
            "block missing required deleterious assay '{}' for rule '{}'",
            rule.assay_name, rule.rule_id
        ))
    })?;
    if assay.signum() < 0 {
        return Err(domain(format!(
            "assay '{}' ({}) must be nonnegative",
            rule.assay_name,
            fmt_rat(assay)
        )));
    }
    let net_cost = if r_cmp(assay, rule.penalty_threshold_pct)?.is_gt() {
        r_mul(
            rule.penalty_rate_per_pct,
            r_sub(assay, rule.penalty_threshold_pct)?,
        )?
    } else if r_cmp(assay, rule.credit_threshold_pct)?.is_lt() {
        r_neg(r_mul(
            rule.credit_rate_per_pct,
            r_sub(rule.credit_threshold_pct, assay)?,
        )?)?
    } else {
        ZERO
    };
    Ok(BlockPenaltyOutcome {
        rule_id: rule.rule_id.clone(),
        assay_name: rule.assay_name.clone(),
        assay_value: assay,
        net_cost_per_dry_tonne: net_cost,
        form: BlendWindowForm::PerBlockPenalty,
    })
}

// ============================================================================
// BD-306: Fixed-Point Cut-Off with Grade-Dependent R(g) & Unit-Basis Guard
// ============================================================================

/// Declared mass unit for costs (`$/t` vs `$/st`; catches Cortez `E183` unit trap).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CostMassBasis {
    MetricTonne,
    ShortTon,
}

/// Declared grade unit (`g/t` vs `oz/st`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GradeBasis {
    GramsPerMetricTonne,
    TroyOzPerShortTon,
}

/// Analytical grade-dependent recovery law for fixed-point cut-off `g = cost / (net * R(g))`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GradeRecoveryLaw {
    /// Constant recovery fraction `R` in `(0, 1]`.
    Constant { recovery: Rat },
    /// Hyperbolic TCM/grade law `R(g) = intercept_frac - slope_coeff * tcm_pct / g`
    /// (e.g. Turquoise Ridge `E182`: `R(g) = 1.0079 - 1.557 * 0.771 / g`, exact rational fixed point).
    HyperbolicTcm {
        intercept_fraction: Rat,
        tcm_slope: Rat,
        tcm_pct: Rat,
        min_recovery: Rat,
        max_recovery: Rat,
    },
}

/// Request to solve exact fixed-point cut-off `g = cost / (net * R(g))` (`BD-306`, `E182`, `E183`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FixedPointCutoffRequest {
    pub scenario_id: String,
    pub total_cost_per_mass_unit: Rat,
    pub cost_mass_basis: CostMassBasis,
    pub metal_price_per_troy_oz: Rat,
    /// Ad-valorem royalty / net-proceeds tax fraction (e.g. AB495 `0.0102` for TRUG, `0` when omitted).
    pub royalty_fraction: Rat,
    pub refining_cost_per_troy_oz: Rat,
    pub grade_basis: GradeBasis,
    /// Optional explicit conversion factor when `cost_mass_basis` differs from `grade_basis`
    /// (`MetricTonne -> ShortTon`: e.g. `0.90718` for Cortez `E183`). Refused if mismatched and absent.
    pub explicit_mass_conversion: Option<Rat>,
    pub recovery_law: GradeRecoveryLaw,
}

/// Certified fixed-point cut-off result verifying `g* * R(g*) * net == cost` (`BD-306`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FixedPointCutoffResult {
    pub scenario_id: String,
    pub grade_basis: GradeBasis,
    pub cost_in_grade_mass_unit: Rat,
    pub net_price_per_grade_metal_unit: Rat,
    pub cutoff_grade: Rat,
    pub recovery_at_cutoff: Rat,
    /// Exact residual `cutoff_grade * recovery_at_cutoff * net_price - cost_in_grade_mass_unit` (`0`).
    pub balance_residual: Rat,
    pub digest_hex: String,
}

/// Exact SI grams per troy ounce as rational `311034768 / 10_000_000`.
fn grams_per_troy_oz_rat() -> Result<Rat, Refusal> {
    rat(311_034_768, 10_000_000)
}

/// Solve exact fixed-point cut-off `g = cost / (net * R(g))` (`BD-306`, `E182`, `E183`).
///
/// Explicitly refuses mismatched `$/t` vs `$/st` bases unless `explicit_mass_conversion` is supplied.
pub fn solve_fixed_point_cutoff(
    req: &FixedPointCutoffRequest,
) -> Result<FixedPointCutoffResult, Refusal> {
    if !is_valid_id(&req.scenario_id) {
        return Err(domain("fixed-point cutoff scenario_id must be valid"));
    }
    if req.total_cost_per_mass_unit.signum() <= 0
        || req.metal_price_per_troy_oz.signum() <= 0
        || req.royalty_fraction.signum() < 0
        || r_cmp(req.royalty_fraction, ONE)?.is_ge()
        || req.refining_cost_per_troy_oz.signum() < 0
    {
        return Err(domain(
            "fixed-point cutoff requires positive cost/price, royalty in [0, 1), refining >= 0",
        ));
    }

    // Enforce explicit unit alignment between cost mass basis and grade mass basis (E183 trap).
    let needs_conversion = !matches!(
        (req.cost_mass_basis, req.grade_basis),
        (CostMassBasis::MetricTonne, GradeBasis::GramsPerMetricTonne)
            | (CostMassBasis::ShortTon, GradeBasis::TroyOzPerShortTon)
    );
    let cost_aligned = if needs_conversion {
        let factor = req.explicit_mass_conversion.ok_or_else(|| {
            unit_refusal(
                "cost_mass_basis and grade_basis disagree (e.g. $/t vs oz/st); supply explicit_mass_conversion (E183)",
            )
        })?;
        if factor.signum() <= 0 {
            return Err(domain("explicit_mass_conversion must be strictly positive"));
        }
        r_mul(req.total_cost_per_mass_unit, factor)?
    } else if req.explicit_mass_conversion.is_some() {
        return Err(unit_refusal(
            "explicit_mass_conversion supplied when cost_mass_basis already matches grade_basis",
        ));
    } else {
        req.total_cost_per_mass_unit
    };

    let net_per_oz = r_sub(
        r_mul(
            req.metal_price_per_troy_oz,
            r_sub(ONE, req.royalty_fraction)?,
        )?,
        req.refining_cost_per_troy_oz,
    )?;
    if net_per_oz.signum() <= 0 {
        return Err(domain(
            "net realised metal price after royalty and refining must be strictly positive",
        ));
    }

    let net_per_grade_unit = match req.grade_basis {
        GradeBasis::GramsPerMetricTonne => r_div(net_per_oz, grams_per_troy_oz_rat()?)?,
        GradeBasis::TroyOzPerShortTon => net_per_oz,
    };

    let (cutoff_grade, recovery_at_cutoff) = match &req.recovery_law {
        GradeRecoveryLaw::Constant { recovery } => {
            if recovery.signum() <= 0 || r_cmp(*recovery, ONE)?.is_gt() {
                return Err(domain("constant recovery fraction must lie in (0, 1]"));
            }
            let g = r_div(cost_aligned, r_mul(net_per_grade_unit, *recovery)?)?;
            (g, *recovery)
        }
        GradeRecoveryLaw::HyperbolicTcm {
            intercept_fraction,
            tcm_slope,
            tcm_pct,
            min_recovery,
            max_recovery,
        } => {
            if intercept_fraction.signum() <= 0
                || tcm_slope.signum() < 0
                || tcm_pct.signum() < 0
                || min_recovery.signum() <= 0
                || r_cmp(*max_recovery, ONE)?.is_gt()
                || r_cmp(*min_recovery, *max_recovery)?.is_gt()
            {
                return Err(domain(
                    "invalid hyperbolic TCM recovery law parameters or recovery bounds",
                ));
            }
            // Solve g * (intercept - tcm_slope * tcm_pct / g) = cost / net
            // => intercept * g - tcm_slope * tcm_pct = cost / net
            // => g* = (cost / net + tcm_slope * tcm_pct) / intercept
            let rhs = r_div(cost_aligned, net_per_grade_unit)?;
            let tail_term = r_mul(*tcm_slope, *tcm_pct)?;
            let g = r_div(r_add(rhs, tail_term)?, *intercept_fraction)?;
            if g.signum() <= 0 {
                return Err(domain("fixed-point cutoff grade is non-positive"));
            }
            let rec = r_sub(*intercept_fraction, r_div(tail_term, g)?)?;
            if r_cmp(rec, *min_recovery)?.is_lt() || r_cmp(rec, *max_recovery)?.is_gt() {
                return Err(domain(format!(
                    "fixed-point recovery ({}) lies outside declared validity range [{}, {}]",
                    fmt_rat(rec),
                    fmt_rat(*min_recovery),
                    fmt_rat(*max_recovery)
                )));
            }
            (g, rec)
        }
    };

    let residual = r_sub(
        r_mul(r_mul(cutoff_grade, recovery_at_cutoff)?, net_per_grade_unit)?,
        cost_aligned,
    )?;

    let mut enc = Encoder::new_frame(*b"FPCO", 1);
    enc.put_str(&req.scenario_id);
    enc_rat(&mut enc, cost_aligned);
    enc_rat(&mut enc, net_per_grade_unit);
    enc_rat(&mut enc, cutoff_grade);
    enc_rat(&mut enc, recovery_at_cutoff);
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(FixedPointCutoffResult {
        scenario_id: req.scenario_id.clone(),
        grade_basis: req.grade_basis,
        cost_in_grade_mass_unit: cost_aligned,
        net_price_per_grade_metal_unit: net_per_grade_unit,
        cutoff_grade,
        recovery_at_cutoff,
        balance_residual: residual,
        digest_hex,
    })
}

// ============================================================================
// BD-306: Dilution Carrying Deleterious Attributes (TRUG Dilution Fixture)
// ============================================================================

/// An ore or wall-rock dilution parcel carrying grade AND deleterious chemistry (`BD-306`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChemistryParcel {
    pub parcel_id: String,
    pub dry_tonnes: Rat,
    pub grade: Rat,
    /// Map of deleterious chemistry attributes (e.g. `"CO3_pct"`, `"TCM_pct"`, `"As_ppm"`, `"SS_pct"`).
    pub deleterious_assays: BTreeMap<String, Rat>,
}

/// Result of mixing an ore block with wall-rock dilution that carries deleterious chemistry (`BD-306`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DilutedBlockResult {
    pub block_id: String,
    pub ore_tonnes: Rat,
    pub dilution_tonnes: Rat,
    pub dilution_ratio: Rat,
    pub diluted_tonnes: Rat,
    pub diluted_grade: Rat,
    pub diluted_assays: BTreeMap<String, Rat>,
    pub penalty_before: Option<BlockPenaltyOutcome>,
    pub penalty_after: Option<BlockPenaltyOutcome>,
    pub digest_hex: String,
}

/// Mix an ore parcel with wall-rock dilution carrying its own grade and deleterious attributes (`BD-306`).
///
/// Refuses mismatched deleterious attribute schemas (wall rock cannot silently omit a tracked
/// deleterious element to masquerade as chemically inert zero waste).
pub fn dilute_block_with_deleterious_attributes(
    ore: &ChemistryParcel,
    wall_rock: &ChemistryParcel,
    penalty_rule: Option<&PerBlockPenaltyRule>,
) -> Result<DilutedBlockResult, Refusal> {
    if !is_valid_id(&ore.parcel_id) || !is_valid_id(&wall_rock.parcel_id) {
        return Err(domain("ore and wall_rock parcel_ids must be valid"));
    }
    if ore.dry_tonnes.signum() <= 0
        || wall_rock.dry_tonnes.signum() < 0
        || ore.grade.signum() < 0
        || wall_rock.grade.signum() < 0
    {
        return Err(domain(
            "dilution requires ore tonnes > 0, wall_rock tonnes >= 0, and nonnegative grades",
        ));
    }
    if ore.deleterious_assays.len() != wall_rock.deleterious_assays.len()
        || !ore
            .deleterious_assays
            .keys()
            .eq(wall_rock.deleterious_assays.keys())
    {
        return Err(not_observable(
            "wall_rock dilution must declare the exact same deleterious assay keys as ore (no silent zero-assay waste)",
        ));
    }
    let diluted_tonnes = r_add(ore.dry_tonnes, wall_rock.dry_tonnes)?;
    let diluted_grade = r_div(
        r_add(
            r_mul(ore.dry_tonnes, ore.grade)?,
            r_mul(wall_rock.dry_tonnes, wall_rock.grade)?,
        )?,
        diluted_tonnes,
    )?;
    let dilution_ratio = r_div(wall_rock.dry_tonnes, ore.dry_tonnes)?;

    let mut diluted_assays = BTreeMap::new();
    for (name, &ore_val) in &ore.deleterious_assays {
        let &wall_val = wall_rock
            .deleterious_assays
            .get(name)
            .ok_or_else(|| not_observable("missing wall_rock assay key"))?;
        if ore_val.signum() < 0 || wall_val.signum() < 0 {
            return Err(domain(format!(
                "deleterious assay '{name}' must be nonnegative on both ore and wall_rock"
            )));
        }
        let mixed = r_div(
            r_add(
                r_mul(ore.dry_tonnes, ore_val)?,
                r_mul(wall_rock.dry_tonnes, wall_val)?,
            )?,
            diluted_tonnes,
        )?;
        diluted_assays.insert(name.clone(), mixed);
    }

    let (penalty_before, penalty_after) = if let Some(rule) = penalty_rule {
        (
            Some(evaluate_block_blend_penalty(rule, &ore.deleterious_assays)?),
            Some(evaluate_block_blend_penalty(rule, &diluted_assays)?),
        )
    } else {
        (None, None)
    };

    let mut enc = Encoder::new_frame(*b"DILB", 1);
    enc.put_str(&ore.parcel_id);
    enc.put_str(&wall_rock.parcel_id);
    enc_rat(&mut enc, diluted_tonnes);
    enc_rat(&mut enc, diluted_grade);
    for (k, &v) in &diluted_assays {
        enc.put_str(k);
        enc_rat(&mut enc, v);
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(DilutedBlockResult {
        block_id: format!("{}+{}", ore.parcel_id, wall_rock.parcel_id),
        ore_tonnes: ore.dry_tonnes,
        dilution_tonnes: wall_rock.dry_tonnes,
        dilution_ratio,
        diluted_tonnes,
        diluted_grade,
        diluted_assays,
        penalty_before,
        penalty_after,
        digest_hex,
    })
}

// ============================================================================
// BD-319: Two-Sided Refractory Feed Windows & Autoclave Campaign Mode-Switching
// ============================================================================

/// Two-sided stoichiometric feed constraint on one element/attribute (`L <= a_blend <= U`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TwoSidedAssayLimit {
    pub assay_name: String,
    pub min_value: Option<Rat>,
    pub max_value: Option<Rat>,
}

/// Source-dependent preg-rob feed cap (`Carlin TR E173`: `< 40%` GS/SA OP, `< 60%` GQ/Goldstar OP).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourcePregRobCap {
    pub source_class: String,
    pub max_preg_rob_pct: Rat,
}

/// Complete two-sided stoichiometric feed window for a refractory circuit (`BD-319`, §15.6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefractoryCircuitWindow {
    pub circuit_id: String,
    pub dry_tonnes_cap: Rat,
    pub limits: Vec<TwoSidedAssayLimit>,
    /// Optional per-source-class upper cap on `"preg_rob_pct"` (`E173`).
    pub source_preg_rob_caps: BTreeMap<String, Rat>,
}

impl RefractoryCircuitWindow {
    /// Goldstrike roaster two-sided feed window (`FACT E172`, Carlin TR Table 13-7):
    /// `SS 0.8–1.8%`, `CO3 >= 14%`, `TCM 0.8–1.2%`, `As <= 1,800 ppm`.
    pub fn goldstrike_roaster_table_13_7(dry_tonnes_cap: Rat) -> Result<Self, Refusal> {
        let win = Self {
            circuit_id: "carlin.goldstrike_roaster.t13_7@v1".to_string(),
            dry_tonnes_cap,
            limits: vec![
                TwoSidedAssayLimit {
                    assay_name: "SS_pct".to_string(),
                    min_value: Some(rat(8, 10)?),
                    max_value: Some(rat(18, 10)?),
                },
                TwoSidedAssayLimit {
                    assay_name: "CO3_pct".to_string(),
                    min_value: Some(Rat::from_integer(14)),
                    max_value: None,
                },
                TwoSidedAssayLimit {
                    assay_name: "TCM_pct".to_string(),
                    min_value: Some(rat(8, 10)?),
                    max_value: Some(rat(12, 10)?),
                },
                TwoSidedAssayLimit {
                    assay_name: "As_ppm".to_string(),
                    min_value: None,
                    max_value: Some(Rat::from_integer(1_800)),
                },
            ],
            source_preg_rob_caps: BTreeMap::new(),
        };
        win.validate()?;
        Ok(win)
    }

    /// Gold Quarry roaster two-sided feed window (`FACT E172`, Carlin TR Table 13-8):
    /// `SS 1.4–2.5%`, `CO3 10–18%`, `TCM 0.4–0.75%`, `As <= 1,800 ppm`, `Hg <= 25 ppm`.
    pub fn gold_quarry_roaster_table_13_8(dry_tonnes_cap: Rat) -> Result<Self, Refusal> {
        let win = Self {
            circuit_id: "carlin.gold_quarry_roaster.t13_8@v1".to_string(),
            dry_tonnes_cap,
            limits: vec![
                TwoSidedAssayLimit {
                    assay_name: "SS_pct".to_string(),
                    min_value: Some(rat(14, 10)?),
                    max_value: Some(rat(25, 10)?),
                },
                TwoSidedAssayLimit {
                    assay_name: "CO3_pct".to_string(),
                    min_value: Some(Rat::from_integer(10)),
                    max_value: Some(Rat::from_integer(18)),
                },
                TwoSidedAssayLimit {
                    assay_name: "TCM_pct".to_string(),
                    min_value: Some(rat(4, 10)?),
                    max_value: Some(rat(75, 100)?),
                },
                TwoSidedAssayLimit {
                    assay_name: "As_ppm".to_string(),
                    min_value: None,
                    max_value: Some(Rat::from_integer(1_800)),
                },
                TwoSidedAssayLimit {
                    assay_name: "Hg_ppm".to_string(),
                    min_value: None,
                    max_value: Some(Rat::from_integer(25)),
                },
            ],
            source_preg_rob_caps: BTreeMap::new(),
        };
        win.validate()?;
        Ok(win)
    }

    /// Goldstrike autoclave alkaline-mode feed window (`FACT E173, E659`, Carlin TR Table 13-9):
    /// `CO3 >= 8%`, plus source-dependent preg-rob caps (`< 40%` Goldstrike/South Arturo OP,
    /// `< 60%` Gold Quarry/Goldstar OP).
    pub fn goldstrike_autoclave_alkaline_table_13_9(dry_tonnes_cap: Rat) -> Result<Self, Refusal> {
        let mut caps = BTreeMap::new();
        caps.insert("goldstrike_op".to_string(), Rat::from_integer(40));
        caps.insert("south_arturo_op".to_string(), Rat::from_integer(40));
        caps.insert("gold_quarry_op".to_string(), Rat::from_integer(60));
        caps.insert("goldstar_op".to_string(), Rat::from_integer(60));
        let win = Self {
            circuit_id: "carlin.goldstrike_autoclave_alkaline.t13_9@v1".to_string(),
            dry_tonnes_cap,
            limits: vec![TwoSidedAssayLimit {
                assay_name: "CO3_pct".to_string(),
                min_value: Some(Rat::from_integer(8)),
                max_value: None,
            }],
            source_preg_rob_caps: caps,
        };
        win.validate()?;
        Ok(win)
    }

    /// Goldstrike autoclave acid-mode feed window (`FACT E173, E659`, Carlin TR Table 13-10):
    /// `SS <= 2.8%`, `CO3 <= 8%`, plus source-dependent preg-rob caps.
    pub fn goldstrike_autoclave_acid_table_13_10(dry_tonnes_cap: Rat) -> Result<Self, Refusal> {
        let mut caps = BTreeMap::new();
        caps.insert("goldstrike_op".to_string(), Rat::from_integer(40));
        caps.insert("south_arturo_op".to_string(), Rat::from_integer(40));
        caps.insert("gold_quarry_op".to_string(), Rat::from_integer(60));
        caps.insert("goldstar_op".to_string(), Rat::from_integer(60));
        let win = Self {
            circuit_id: "carlin.goldstrike_autoclave_acid.t13_10@v1".to_string(),
            dry_tonnes_cap,
            limits: vec![
                TwoSidedAssayLimit {
                    assay_name: "SS_pct".to_string(),
                    min_value: None,
                    max_value: Some(rat(28, 10)?),
                },
                TwoSidedAssayLimit {
                    assay_name: "CO3_pct".to_string(),
                    min_value: None,
                    max_value: Some(Rat::from_integer(8)),
                },
            ],
            source_preg_rob_caps: caps,
        };
        win.validate()?;
        Ok(win)
    }

    /// Validate circuit window definitions.
    pub fn validate(&self) -> Result<(), Refusal> {
        if !is_valid_id(&self.circuit_id)
            || self.dry_tonnes_cap.signum() <= 0
            || self.limits.len() > MAX_REFRACTORY_ASSAYS
        {
            return Err(domain(
                "invalid refractory circuit_id, capacity, or assay limit count",
            ));
        }
        let mut seen = BTreeSet::new();
        for lim in &self.limits {
            if !is_valid_id(&lim.assay_name) || !seen.insert(lim.assay_name.as_str()) {
                return Err(domain(format!(
                    "empty or duplicate assay limit '{}'",
                    lim.assay_name
                )));
            }
            if lim.min_value.is_none() && lim.max_value.is_none() {
                return Err(domain(format!(
                    "assay limit '{}' must specify at least min_value or max_value",
                    lim.assay_name
                )));
            }
            if let Some(lo) = lim.min_value
                && lo.signum() < 0
            {
                return Err(domain("assay lower limit must be nonnegative"));
            }
            if let Some(hi) = lim.max_value
                && hi.signum() < 0
            {
                return Err(domain("assay upper limit must be nonnegative"));
            }
            if let (Some(lo), Some(hi)) = (lim.min_value, lim.max_value)
                && r_cmp(lo, hi)?.is_gt()
            {
                return Err(domain(format!(
                    "assay limit '{}' has min ({}) > max ({})",
                    lim.assay_name,
                    fmt_rat(lo),
                    fmt_rat(hi)
                )));
            }
        }
        for (src, &cap) in &self.source_preg_rob_caps {
            if !is_valid_id(src) || cap.signum() < 0 || r_cmp(cap, Rat::from_integer(100))?.is_gt()
            {
                return Err(domain(format!(
                    "invalid source preg-rob cap for '{src}': {}",
                    fmt_rat(cap)
                )));
            }
        }
        Ok(())
    }
}

/// One candidate ore parcel offered to a refractory blend LP (`BD-319`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefractoryParcel {
    pub parcel_id: String,
    pub source_class: String,
    pub available_dry_tonnes: Rat,
    /// Net contribution per dry tonne in declared currency (after recovery, haul, proc, royalty).
    pub margin_per_dry_tonne: Rat,
    pub assays: BTreeMap<String, Rat>,
}

/// Certified exact solution to one single-period two-sided refractory blend LP (`BD-319`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefractoryBlendSolution {
    pub circuit_id: String,
    pub selected_tonnes_by_parcel: BTreeMap<String, Rat>,
    pub total_tonnes: Rat,
    pub total_contribution: Rat,
    pub blended_assays: BTreeMap<String, Rat>,
    pub form: BlendWindowForm,
    pub digest_hex: String,
}

/// Solve an exact single-period two-sided refractory blend LP (`BD-319`, §15.6).
///
/// Enforces:
/// - `0 <= x_s <= available_dry_tonnes_s`
/// - `sum x_s <= dry_tonnes_cap`
/// - `L_e * sum x_s <= sum a_{s,e} x_s <= U_e * sum x_s` for every declared two-sided limit `e`
/// - source-dependent preg-rob caps (`E173`): parcels exceeding their source class cap are ineligible (`x_s = 0`).
pub fn solve_refractory_blend(
    window: &RefractoryCircuitWindow,
    parcels: &[RefractoryParcel],
) -> Result<RefractoryBlendSolution, Refusal> {
    window.validate()?;
    if parcels.is_empty() || parcels.len() > MAX_REFRACTORY_PARCELS {
        return Err(domain(format!(
            "refractory blend requires 1..={MAX_REFRACTORY_PARCELS} parcels"
        )));
    }
    let mut seen = BTreeSet::new();
    let mut eligible = Vec::with_capacity(parcels.len());
    for p in parcels {
        if !is_valid_id(&p.parcel_id)
            || !is_valid_id(&p.source_class)
            || !seen.insert(p.parcel_id.as_str())
            || p.available_dry_tonnes.signum() < 0
        {
            return Err(domain(format!(
                "invalid or duplicate refractory parcel '{}'",
                p.parcel_id
            )));
        }
        for lim in &window.limits {
            let &val = p.assays.get(&lim.assay_name).ok_or_else(|| {
                not_observable(format!(
                    "parcel '{}' missing required assay '{}' for circuit '{}'",
                    p.parcel_id, lim.assay_name, window.circuit_id
                ))
            })?;
            if val.signum() < 0 {
                return Err(domain(format!(
                    "parcel '{}' assay '{}' must be nonnegative",
                    p.parcel_id, lim.assay_name
                )));
            }
        }
        // Source-dependent preg-rob feed cap (Carlin TR E173).
        let mut allowed = true;
        if let Some(&cap_pct) = window.source_preg_rob_caps.get(&p.source_class) {
            let &preg_rob = p.assays.get("preg_rob_pct").ok_or_else(|| {
                not_observable(format!(
                    "parcel '{}' (source_class '{}') missing 'preg_rob_pct' required by circuit '{}'",
                    p.parcel_id, p.source_class, window.circuit_id
                ))
            })?;
            if preg_rob.signum() < 0 {
                return Err(domain("preg_rob_pct must be nonnegative"));
            }
            if r_cmp(preg_rob, cap_pct)?.is_ge() {
                allowed = false;
            }
        }
        eligible.push(allowed);
    }

    let n = parcels.len();
    let mut rows: Vec<Vec<Rat>> = Vec::new();
    let mut rhs: Vec<Rat> = Vec::new();

    // Per-parcel tonnage bounds (0 if disallowed by source preg-rob cap).
    for (i, p) in parcels.iter().enumerate() {
        let mut row = vec![ZERO; n];
        row[i] = ONE;
        rows.push(row);
        rhs.push(if eligible[i] {
            p.available_dry_tonnes
        } else {
            ZERO
        });
    }

    // Circuit total dry-tonnes capacity.
    rows.push(vec![ONE; n]);
    rhs.push(window.dry_tonnes_cap);

    // Two-sided stoichiometric feed windows:
    // Upper: sum (a_{s,e} - U_e) x_s <= 0
    // Lower: sum (L_e - a_{s,e}) x_s <= 0
    for lim in &window.limits {
        if let Some(hi) = lim.max_value {
            let mut row = Vec::with_capacity(n);
            for p in parcels {
                let a = p
                    .assays
                    .get(&lim.assay_name)
                    .copied()
                    .ok_or_else(|| not_observable("missing assay"))?;
                row.push(r_sub(a, hi)?);
            }
            rows.push(row);
            rhs.push(ZERO);
        }
        if let Some(lo) = lim.min_value {
            let mut row = Vec::with_capacity(n);
            for p in parcels {
                let a = p
                    .assays
                    .get(&lim.assay_name)
                    .copied()
                    .ok_or_else(|| not_observable("missing assay"))?;
                row.push(r_sub(lo, a)?);
            }
            rows.push(row);
            rhs.push(ZERO);
        }
    }

    let objective: Vec<Rat> = parcels.iter().map(|p| p.margin_per_dry_tonne).collect();
    let opt = match maximize_nonnegative(&rows, &rhs, &objective) {
        Ok(sol) => sol,
        Err(LinearMaximumError::Infeasible) => {
            return Err(domain(format!(
                "refractory blend infeasible for circuit '{}'",
                window.circuit_id
            )));
        }
        Err(LinearMaximumError::Uncertified(reason)) => return Err(numerical(reason)),
    };

    // If best contribution is zero (or negative isn't possible since x=0 is always feasible), stay idle.
    let idle = opt.objective == ZERO;
    let mut selected_tonnes_by_parcel = BTreeMap::new();
    let mut total_tonnes = ZERO;
    for (p, &val) in parcels.iter().zip(&opt.variables) {
        let qty = if idle { ZERO } else { val };
        selected_tonnes_by_parcel.insert(p.parcel_id.clone(), qty);
        total_tonnes = r_add(total_tonnes, qty)?;
    }

    let mut blended_assays = BTreeMap::new();
    if total_tonnes.signum() > 0 {
        for lim in &window.limits {
            let mut num = ZERO;
            for p in parcels {
                let qty = selected_tonnes_by_parcel
                    .get(&p.parcel_id)
                    .copied()
                    .unwrap_or(ZERO);
                if qty.signum() > 0 {
                    let a = p
                        .assays
                        .get(&lim.assay_name)
                        .copied()
                        .ok_or_else(|| not_observable("missing assay"))?;
                    num = r_add(num, r_mul(qty, a)?)?;
                }
            }
            blended_assays.insert(lim.assay_name.clone(), r_div(num, total_tonnes)?);
        }
    }

    let mut enc = Encoder::new_frame(*b"RBLD", 1);
    enc.put_str(&window.circuit_id);
    enc_rat(&mut enc, total_tonnes);
    enc_rat(&mut enc, opt.objective);
    for (id, &t) in &selected_tonnes_by_parcel {
        enc.put_str(id);
        enc_rat(&mut enc, t);
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(RefractoryBlendSolution {
        circuit_id: window.circuit_id.clone(),
        selected_tonnes_by_parcel,
        total_tonnes,
        total_contribution: opt.objective,
        blended_assays,
        form: BlendWindowForm::ScheduleCap,
        digest_hex,
    })
}

/// Exclusive autoclave campaign mode (`Carlin Tables 13-9, 13-10, 13-13, 13-14`, `E659`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AutoclaveMode {
    Alkaline,
    Acid,
}

impl AutoclaveMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Alkaline => "alkaline",
            Self::Acid => "acid",
        }
    }

    const fn index(self) -> usize {
        match self {
            Self::Alkaline => 0,
            Self::Acid => 1,
        }
    }
}

/// One period's candidate autoclave parcels (margin already incorporates alkaline vs acid recovery
/// curve `Tables 13-13/13-14`, where acid enjoys ~+8.09 percentage-point uplift, `E659`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoclavePeriodOffer {
    pub period_id: String,
    pub alkaline_window: RefractoryCircuitWindow,
    pub acid_window: RefractoryCircuitWindow,
    pub alkaline_parcels: Vec<RefractoryParcel>,
    pub acid_parcels: Vec<RefractoryParcel>,
    pub discount_factor: Rat,
}

/// Request to optimize multi-period exclusive autoclave campaign modes with switching cost (`BD-319`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoclaveCampaignRequest {
    pub plant_id: String,
    pub initial_mode: AutoclaveMode,
    /// Undiscounted switching cost `c_switch >= 0` charged whenever `y_t != y_{t-1}` (`§15.6`).
    pub mode_switch_cost: Rat,
    pub periods: Vec<AutoclavePeriodOffer>,
}

/// Selected campaign mode and exact blend outcome for one period.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoclavePeriodDecision {
    pub period_id: String,
    pub mode: AutoclaveMode,
    pub switched_from_previous: bool,
    pub discounted_switch_cost: Rat,
    pub discounted_blend_contribution: Rat,
    pub blend: RefractoryBlendSolution,
}

/// Globally optimal multi-period autoclave campaign schedule (exact DP over `{Alkaline, Acid}`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoclaveCampaignSchedule {
    pub plant_id: String,
    pub decisions: Vec<AutoclavePeriodDecision>,
    pub total_switches: usize,
    pub total_discounted_net_value: Rat,
    pub digest_hex: String,
}

/// Solve exact multi-period autoclave campaign mode-switching (`BD-319`, §15.6, `E659`).
///
/// Uses exact rational dynamic programming across periods over `{Alkaline, Acid}` with exact
/// single-period two-sided blend LPs and switching cost `c_switch * |y_t - y_{t-1}|`.
/// Deterministic tie-breaking: keeps the incumbent previous mode, else prefers `Alkaline`.
pub fn solve_autoclave_campaign_schedule(
    req: &AutoclaveCampaignRequest,
) -> Result<AutoclaveCampaignSchedule, Refusal> {
    if !is_valid_id(&req.plant_id)
        || req.periods.is_empty()
        || req.periods.len() > MAX_CAMPAIGN_PERIODS
        || req.mode_switch_cost.signum() < 0
    {
        return Err(domain(format!(
            "autoclave campaign requires valid plant_id, 1..={MAX_CAMPAIGN_PERIODS} periods, and switch cost >= 0"
        )));
    }

    let n_periods = req.periods.len();
    let mut period_blends: Vec<[RefractoryBlendSolution; 2]> = Vec::with_capacity(n_periods);
    let mut period_disc_contrib: Vec<[Rat; 2]> = Vec::with_capacity(n_periods);
    let mut period_disc_switch: Vec<Rat> = Vec::with_capacity(n_periods);

    for offer in &req.periods {
        if !is_valid_id(&offer.period_id)
            || offer.discount_factor.signum() <= 0
            || r_cmp(offer.discount_factor, ONE)?.is_gt()
        {
            return Err(domain(format!(
                "invalid period_id or discount_factor in autoclave period '{}'",
                offer.period_id
            )));
        }
        let alk = solve_refractory_blend(&offer.alkaline_window, &offer.alkaline_parcels)?;
        let acid = solve_refractory_blend(&offer.acid_window, &offer.acid_parcels)?;
        let c_alk = r_mul(alk.total_contribution, offer.discount_factor)?;
        let c_acid = r_mul(acid.total_contribution, offer.discount_factor)?;
        let sw = r_mul(req.mode_switch_cost, offer.discount_factor)?;
        period_blends.push([alk, acid]);
        period_disc_contrib.push([c_alk, c_acid]);
        period_disc_switch.push(sw);
    }

    let modes = [AutoclaveMode::Alkaline, AutoclaveMode::Acid];
    let mut dp = vec![[ZERO; 2]; n_periods];
    let mut parent = vec![[AutoclaveMode::Alkaline; 2]; n_periods];

    // Period 0 transition from req.initial_mode.
    for m in modes {
        let sw = if m == req.initial_mode {
            ZERO
        } else {
            period_disc_switch[0]
        };
        dp[0][m.index()] = r_sub(period_disc_contrib[0][m.index()], sw)?;
        parent[0][m.index()] = req.initial_mode;
    }

    // Forward exact DP.
    for t in 1..n_periods {
        for cur in modes {
            // Evaluate staying in `cur` first for deterministic no-switch tie-breaking.
            let prev_order = if cur == AutoclaveMode::Alkaline {
                [AutoclaveMode::Alkaline, AutoclaveMode::Acid]
            } else {
                [AutoclaveMode::Acid, AutoclaveMode::Alkaline]
            };
            let mut best_val: Option<Rat> = None;
            let mut best_prev = prev_order[0];
            for prev in prev_order {
                let sw = if prev == cur {
                    ZERO
                } else {
                    period_disc_switch[t]
                };
                let cand = r_add(
                    dp[t - 1][prev.index()],
                    r_sub(period_disc_contrib[t][cur.index()], sw)?,
                )?;
                let take = match best_val {
                    None => true,
                    Some(bv) => r_cmp(cand, bv)?.is_gt(),
                };
                if take {
                    best_val = Some(cand);
                    best_prev = prev;
                }
            }
            dp[t][cur.index()] = best_val.ok_or_else(|| numerical("empty DP transition"))?;
            parent[t][cur.index()] = best_prev;
        }
    }

    let last = n_periods - 1;
    let final_mode = if r_cmp(dp[last][1], dp[last][0])?.is_gt() {
        AutoclaveMode::Acid
    } else {
        AutoclaveMode::Alkaline
    };
    let total_net = dp[last][final_mode.index()];

    // Backtrack optimal mode trajectory.
    let mut chosen = vec![AutoclaveMode::Alkaline; n_periods];
    chosen[last] = final_mode;
    for t in (1..n_periods).rev() {
        chosen[t - 1] = parent[t][chosen[t].index()];
    }

    let mut decisions = Vec::with_capacity(n_periods);
    let mut total_switches = 0usize;
    let mut prev_mode = req.initial_mode;
    let mut enc = Encoder::new_frame(*b"ACMP", 1);
    enc.put_str(&req.plant_id);
    enc.put_u64(n_periods as u64);
    for t in 0..n_periods {
        let mode = chosen[t];
        let switched = mode != prev_mode;
        if switched {
            total_switches += 1;
        }
        let disc_sw = if switched {
            period_disc_switch[t]
        } else {
            ZERO
        };
        let disc_contrib = period_disc_contrib[t][mode.index()];
        let blend = period_blends[t][mode.index()].clone();
        enc.put_str(&req.periods[t].period_id);
        enc.put_str(mode.as_str());
        enc_rat(&mut enc, disc_contrib);
        enc_rat(&mut enc, disc_sw);
        decisions.push(AutoclavePeriodDecision {
            period_id: req.periods[t].period_id.clone(),
            mode,
            switched_from_previous: switched,
            discounted_switch_cost: disc_sw,
            discounted_blend_contribution: disc_contrib,
            blend,
        });
        prev_mode = mode;
    }
    enc_rat(&mut enc, total_net);
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(AutoclaveCampaignSchedule {
        plant_id: req.plant_id.clone(),
        decisions,
        total_switches,
        total_discounted_net_value: total_net,
        digest_hex,
    })
}

// ============================================================================
// BD-319: Four Corners Affine Bivariate (Au, As) Roaster Recovery (Table 13-16)
// ============================================================================

/// Validity bounds and block inputs for Four Corners roaster recovery (`Carlin Table 13-16`, `E661`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FourCornersBlockInput {
    pub block_id: String,
    /// Gold grade `g` in troy oz per short ton (`opt`).
    pub grade_opt: Rat,
    /// Arsenic assay `As` in ppm (`>= 0`).
    pub arsenic_ppm: Rat,
    /// Minimum fitted grade `opt` (`> 0`).
    pub valid_grade_min_opt: Rat,
    /// Maximum fitted grade `opt`.
    pub valid_grade_max_opt: Rat,
    /// Maximum fitted arsenic `ppm`.
    pub valid_arsenic_max_ppm: Rat,
}

/// Exact affine Four Corners roaster recovery result (`Table 13-16`, `E661`).
///
/// Formula:
/// - Tail grade `T = 1.821e-5 * As + 0.127 * g - 4.890e-4` (`opt`)
/// - Recovered grade `g_rec = g - T = 0.873 * g - 1.821e-5 * As + 4.890e-4` (`opt`)
/// - Implied fractional recovery `R = g_rec / g`
///
/// Enters the LP directly as an exact per-block affine coefficient rather than a separate As penalty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FourCornersRecoveryResult {
    pub block_id: String,
    pub tail_grade_opt: Rat,
    pub recovered_grade_opt: Rat,
    pub recovery_fraction: Rat,
    pub lp_grade_coeff: Rat,
    pub lp_arsenic_ppm_coeff: Rat,
    pub lp_intercept_opt: Rat,
    pub digest_hex: String,
}

/// Evaluate Four Corners roaster affine `(Au, As)` recovery (`BD-319`, `Carlin Table 13-16`, `E661`).
pub fn evaluate_four_corners_roaster(
    input: &FourCornersBlockInput,
) -> Result<FourCornersRecoveryResult, Refusal> {
    if !is_valid_id(&input.block_id)
        || input.valid_grade_min_opt.signum() <= 0
        || r_cmp(input.valid_grade_min_opt, input.valid_grade_max_opt)?.is_gt()
        || input.valid_arsenic_max_ppm.signum() < 0
    {
        return Err(domain("invalid Four Corners block_id or validity bounds"));
    }
    if r_cmp(input.grade_opt, input.valid_grade_min_opt)?.is_lt()
        || r_cmp(input.grade_opt, input.valid_grade_max_opt)?.is_gt()
        || input.arsenic_ppm.signum() < 0
        || r_cmp(input.arsenic_ppm, input.valid_arsenic_max_ppm)?.is_gt()
    {
        return Err(domain(format!(
            "Four Corners block '{}' (g={} opt, As={} ppm) lies outside fitted range",
            input.block_id,
            fmt_rat(input.grade_opt),
            fmt_rat(input.arsenic_ppm)
        )));
    }

    // Exact coefficients from Carlin TR Table 13-16 (FACT E661):
    // T = 1.821e-5 * As + 0.127 * g - 4.890e-4
    // g_rec = 0.873 * g - 1.821e-5 * As + 4.890e-4
    let c_as = rat(1_821, 100_000_000)?;
    let c_tail_g = rat(127, 1_000)?;
    let c_intercept = rat(489, 1_000_000)?;
    let lp_grade_coeff = rat(873, 1_000)?;
    let lp_arsenic_ppm_coeff = r_neg(c_as)?;

    let tail_grade_opt = r_sub(
        r_add(
            r_mul(c_as, input.arsenic_ppm)?,
            r_mul(c_tail_g, input.grade_opt)?,
        )?,
        c_intercept,
    )?;
    let recovered_grade_opt = r_add(
        r_add(
            r_mul(lp_grade_coeff, input.grade_opt)?,
            r_mul(lp_arsenic_ppm_coeff, input.arsenic_ppm)?,
        )?,
        c_intercept,
    )?;
    if tail_grade_opt.signum() < 0
        || recovered_grade_opt.signum() < 0
        || r_cmp(recovered_grade_opt, input.grade_opt)?.is_gt()
    {
        return Err(domain(format!(
            "Four Corners affine tail ({}) or recovered grade ({}) left physical bounds [0, g]",
            fmt_rat(tail_grade_opt),
            fmt_rat(recovered_grade_opt)
        )));
    }
    let recovery_fraction = r_div(recovered_grade_opt, input.grade_opt)?;

    let mut enc = Encoder::new_frame(*b"FCNR", 1);
    enc.put_str(&input.block_id);
    enc_rat(&mut enc, input.grade_opt);
    enc_rat(&mut enc, input.arsenic_ppm);
    enc_rat(&mut enc, recovered_grade_opt);
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(FourCornersRecoveryResult {
        block_id: input.block_id.clone(),
        tail_grade_opt,
        recovered_grade_opt,
        recovery_fraction,
        lp_grade_coeff,
        lp_arsenic_ppm_coeff,
        lp_intercept_opt: c_intercept,
        digest_hex,
    })
}

// ============================================================================
// BD-319: Second-Order Jensen Curvature Correction (Table 13-12, E660)
// ============================================================================

/// Recovery response family whose recovered-metal curvature `f(g) = g * R(g)` is analysed (`BD-319`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CurvatureCurveSpec {
    /// Goldstrike roaster exponential law (`Carlin Table 13-12`, `FACT E660`):
    /// `R(g) = a - b * exp(-c * g)` (`g` in `opt`, default `a = 0.9203`, `b = 0.3736`, `c = 12.94`).
    ExponentialRoaster {
        asymptote_frac: Rat,
        amplitude_frac: Rat,
        decay_per_opt: Rat,
    },
    /// Hyperbolic law `R(g) = a - b / g` -> `f(g) = a * g - b` is linear (`f''(g) = 0`, unbiased!).
    HyperbolicLinearMetal {
        intercept_frac: Rat,
        tail_offset: Rat,
    },
    /// Cubic recovery polynomial `R(g) = c0 + c1*g + c2*g^2 + c3*g^3` (`Tables 13-13/13-14`, `E659`).
    CubicRecovery { coeffs: [Rat; 4] },
}

impl CurvatureCurveSpec {
    /// Goldstrike roaster West Leeville / All Others curve (`Carlin Table 13-12`, `FACT E660`):
    /// `R(g) = 0.9203 - 0.3736 * exp(-12.94 * g)` (`g` in opt; inflection at `g = 2 / 12.94 ≈ 5.30 g/t`).
    pub fn goldstrike_roaster_table_13_12_e660() -> Result<Self, Refusal> {
        Ok(Self::ExponentialRoaster {
            asymptote_frac: rat(9_203, 10_000)?,
            amplitude_frac: rat(3_736, 10_000)?,
            decay_per_opt: rat(1_294, 100)?,
        })
    }
}

/// Request for second-order Jensen curvature correction on `f(g) = g * R(g)` (`BD-319`, §15.6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurvatureCorrectionRequest {
    pub block_id: String,
    pub grade_mean: Rat,
    pub grade_sd: Rat,
    pub curve: CurvatureCurveSpec,
}

/// Local convexity classification of `f(g) = g * R(g)` at `grade_mean`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurvatureRegime {
    /// `f''(g) > 0`: plug-in `f(E[g])` understates expected recovered metal (`E[f(g)] > f(E[g])`).
    ConvexUnderstatesPlugIn,
    /// `f''(g) == 0`: `f(g)` is locally linear and unbiased.
    LinearUnbiased,
    /// `f''(g) < 0`: plug-in `f(E[g])` overstates expected recovered metal (`E[f(g)] < f(E[g])`).
    ConcaveOverstatesPlugIn,
}

/// Second-order Jensen curvature correction output (`BD-319`, `E660`).
#[derive(Clone, Debug, PartialEq)]
pub struct CurvatureCorrectionResult {
    pub block_id: String,
    pub recovery_at_mean: Qty<RecoveryFraction>,
    pub plug_in_recovered_metal: Qty<RecoveredMetalPerTonne>,
    pub second_derivative_f: Qty<MetalCurvature>,
    /// `0.5 * f''(g_hat) * sigma_g^2`.
    pub jensen_correction: Qty<RecoveredMetalPerTonne>,
    pub adjusted_recovered_metal: Qty<RecoveredMetalPerTonne>,
    pub regime: CurvatureRegime,
    pub digest_hex: String,
}

/// Evaluate second-order Jensen curvature correction `E[f(g)] - f(E[g]) ≈ 0.5 * f''(g_hat) * sigma^2`
/// (`BD-319`, plan §15.6, `Carlin Table 13-12`, `E660`).
pub fn evaluate_curvature_correction(
    req: &CurvatureCorrectionRequest,
) -> Result<CurvatureCorrectionResult, Refusal> {
    if !is_valid_id(&req.block_id) || req.grade_mean.signum() <= 0 || req.grade_sd.signum() < 0 {
        return Err(domain(
            "curvature correction requires valid block_id, grade_mean > 0, and grade_sd >= 0",
        ));
    }
    let g = req.grade_mean.to_f64();
    let sd = req.grade_sd.to_f64();
    if !(g.is_finite() && g > 0.0 && sd.is_finite() && sd >= 0.0) {
        return Err(numerical("grade_mean or grade_sd overflowed binary64"));
    }

    let (r_mean, f_mean, f_second) = match &req.curve {
        CurvatureCurveSpec::ExponentialRoaster {
            asymptote_frac,
            amplitude_frac,
            decay_per_opt,
        } => {
            let a = asymptote_frac.to_f64();
            let b = amplitude_frac.to_f64();
            let c = decay_per_opt.to_f64();
            if !(a.is_finite()
                && a > 0.0
                && a <= 1.0
                && b.is_finite()
                && b >= 0.0
                && c.is_finite()
                && c > 0.0)
            {
                return Err(domain("invalid exponential roaster curvature parameters"));
            }
            let e = det::exp(-c * g);
            let r = a - b * e;
            if !(r.is_finite() && (0.0..=1.0).contains(&r)) {
                return Err(domain(format!(
                    "exponential roaster recovery ({r}) outside [0, 1] at grade {g}"
                )));
            }
            // f(g) = a*g - b*g*exp(-c*g)
            // f''(g) = b * c * (2 - c*g) * exp(-c*g)
            let f2 = b * c * (2.0 - c * g) * e;
            (r, g * r, f2)
        }
        CurvatureCurveSpec::HyperbolicLinearMetal {
            intercept_frac,
            tail_offset,
        } => {
            let a = intercept_frac.to_f64();
            let b = tail_offset.to_f64();
            if !(a.is_finite() && a > 0.0 && b.is_finite() && b >= 0.0) {
                return Err(domain("invalid hyperbolic linear-metal parameters"));
            }
            let r = a - b / g;
            if !(r.is_finite() && (0.0..=1.0).contains(&r)) {
                return Err(domain(format!(
                    "hyperbolic recovery ({r}) outside [0, 1] at grade {g}"
                )));
            }
            // f(g) = a*g - b => f''(g) == 0 identically.
            (r, g * r, 0.0)
        }
        CurvatureCurveSpec::CubicRecovery { coeffs } => {
            let c0 = coeffs[0].to_f64();
            let c1 = coeffs[1].to_f64();
            let c2 = coeffs[2].to_f64();
            let c3 = coeffs[3].to_f64();
            if !(c0.is_finite() && c1.is_finite() && c2.is_finite() && c3.is_finite()) {
                return Err(domain("invalid cubic recovery coefficients"));
            }
            let r = c0 + g * (c1 + g * (c2 + g * c3));
            if !(r.is_finite() && (0.0..=1.0).contains(&r)) {
                return Err(domain(format!(
                    "cubic recovery ({r}) outside [0, 1] at grade {g}"
                )));
            }
            // f(g) = c0*g + c1*g^2 + c2*g^3 + c3*g^4
            // f''(g) = 2*c1 + 6*c2*g + 12*c3*g^2
            let f2 = 2.0 * c1 + 6.0 * c2 * g + 12.0 * c3 * g * g;
            (r, g * r, f2)
        }
    };

    let jensen = 0.5 * f_second * sd * sd;
    let adjusted = f_mean + jensen;
    if !(f_second.is_finite() && jensen.is_finite() && adjusted.is_finite()) {
        return Err(numerical("curvature correction overflowed binary64"));
    }
    let regime = if f_second > 1e-12 {
        CurvatureRegime::ConvexUnderstatesPlugIn
    } else if f_second < -1e-12 {
        CurvatureRegime::ConcaveOverstatesPlugIn
    } else {
        CurvatureRegime::LinearUnbiased
    };

    let mut enc = Encoder::new_frame(*b"CRVJ", 1);
    enc.put_str(&req.block_id);
    enc.put_u64(r_mean.to_bits());
    enc.put_u64(f_mean.to_bits());
    enc.put_u64(f_second.to_bits());
    enc.put_u64(jensen.to_bits());
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(CurvatureCorrectionResult {
        block_id: req.block_id.clone(),
        recovery_at_mean: Qty::new(r_mean),
        plug_in_recovered_metal: Qty::new(f_mean),
        second_derivative_f: Qty::new(f_second),
        jensen_correction: Qty::new(jensen),
        adjusted_recovered_metal: Qty::new(adjusted),
        regime,
        digest_hex,
    })
}

// ============================================================================
// BD-319: Pueblo Viejo Quartic Sulfur Cost Card & Direct vs Float+POX Split LP
// ============================================================================

/// Pueblo Viejo Flotation + POX quartic sulfur cost card (`Table 15-4`, `Table 15-8`, `FACT E664`).
///
/// Enforces `G-UNIT-4`: `total_sulfur_fraction` MUST be a weight fraction in `[0, 1]`
/// (e.g. `0.0904` for 9.04% S, NEVER `9.04`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PuebloViejoSulfurCostCard {
    pub card_id: String,
    /// Quartic plant cost coefficients `[c0, c1, c2, c3, c4]` in `US$/t`:
    /// `c0 + c1*S + c2*S^2 + c3*S^3 + c4*S^4`.
    pub plant_poly_usd_per_t: [Rat; 5],
    /// Linear power intensity `[p0, p1]` in `kWh/t`: `p0 + p1*S`.
    pub power_kwh_per_t: [Rat; 2],
    /// Power tariff in `US$/kWh`.
    pub power_price_usd_per_kwh: Rat,
    /// Declared valid sulfur-fraction domain `[s_min, s_max]` within `[0, 1]`.
    pub valid_sulfur_min_frac: Rat,
    pub valid_sulfur_max_frac: Rat,
}

impl PuebloViejoSulfurCostCard {
    /// Exact Pueblo Viejo TR Table 15-4 flotation + POX cost card (`FACT E664`):
    /// - Plant: `-1911.2 S^4 + 857.27 S^3 - 128.24 S^2 + 11.236 S + 6.8302 US$/t`
    /// - Power: `(794.9833 S + 22.3323) kWh/t * US$0.07912/kWh`
    /// - Reproduces Table 15-8 at `S = 0.0904`: `$7.30 + $7.45 = $14.76/t` (exact `14.7566...`).
    pub fn table_15_4_e664() -> Result<Self, Refusal> {
        Ok(Self {
            card_id: "pv.float_pox.t15_4.e664@v1".to_string(),
            plant_poly_usd_per_t: [
                rat(68_302, 10_000)?,
                rat(11_236, 1_000)?,
                rat(-12_824, 100)?,
                rat(85_727, 100)?,
                rat(-19_112, 10)?,
            ],
            power_kwh_per_t: [rat(223_323, 10_000)?, rat(7_949_833, 10_000)?],
            power_price_usd_per_kwh: rat(7_912, 100_000)?,
            valid_sulfur_min_frac: ZERO,
            valid_sulfur_max_frac: rat(25, 100)?,
        })
    }

    /// Evaluate exact rational plant, power, and total flotation + POX cost at `sulfur_fraction`.
    /// Refuses `sulfur_fraction > 1` (`G-UNIT-4`: percent-vs-fraction trap) or outside valid domain.
    pub fn evaluate(&self, sulfur_fraction: Rat) -> Result<PuebloViejoSulfurCostOutcome, Refusal> {
        if !is_valid_id(&self.card_id) || self.power_price_usd_per_kwh.signum() < 0 {
            return Err(domain("invalid Pueblo Viejo sulfur cost card"));
        }
        if sulfur_fraction.signum() < 0 {
            return Err(domain("sulfur_fraction must be nonnegative"));
        }
        if r_cmp(sulfur_fraction, ONE)?.is_gt() {
            return Err(unit_refusal(format!(
                "G-UNIT-4 violation: sulfur input ({}) > 1.0 looks like percent instead of weight fraction (use 0.0904, never 9.04)",
                fmt_rat(sulfur_fraction)
            )));
        }
        if r_cmp(sulfur_fraction, self.valid_sulfur_min_frac)?.is_lt()
            || r_cmp(sulfur_fraction, self.valid_sulfur_max_frac)?.is_gt()
        {
            return Err(domain(format!(
                "sulfur_fraction ({}) outside fitted card domain [{}, {}]",
                fmt_rat(sulfur_fraction),
                fmt_rat(self.valid_sulfur_min_frac),
                fmt_rat(self.valid_sulfur_max_frac)
            )));
        }
        // Horner evaluation of quartic plant cost in exact rationals.
        let mut plant = self.plant_poly_usd_per_t[4];
        for i in (0..4).rev() {
            plant = r_add(r_mul(plant, sulfur_fraction)?, self.plant_poly_usd_per_t[i])?;
        }
        let kwh = r_add(
            self.power_kwh_per_t[0],
            r_mul(self.power_kwh_per_t[1], sulfur_fraction)?,
        )?;
        let power = r_mul(kwh, self.power_price_usd_per_kwh)?;
        let total = r_add(plant, power)?;
        if plant.signum() < 0 || power.signum() < 0 || total.signum() < 0 {
            return Err(domain(
                "evaluated Pueblo Viejo sulfur cost is negative outside physical cost domain",
            ));
        }

        let mut enc = Encoder::new_frame(*b"PVSC", 1);
        enc.put_str(&self.card_id);
        enc_rat(&mut enc, sulfur_fraction);
        enc_rat(&mut enc, plant);
        enc_rat(&mut enc, power);
        enc_rat(&mut enc, total);
        let digest_hex = blake3_hash(&enc.finish()).to_hex();

        Ok(PuebloViejoSulfurCostOutcome {
            card_id: self.card_id.clone(),
            sulfur_fraction,
            plant_cost_usd_per_t: plant,
            power_kwh_per_t: kwh,
            power_cost_usd_per_t: power,
            total_variable_cost_usd_per_t: total,
            digest_hex,
        })
    }
}

/// Exact rational evaluation of the Pueblo Viejo Table 15-4/15-8 sulfur cost card (`E664`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PuebloViejoSulfurCostOutcome {
    pub card_id: String,
    pub sulfur_fraction: Rat,
    pub plant_cost_usd_per_t: Rat,
    pub power_kwh_per_t: Rat,
    pub power_cost_usd_per_t: Rat,
    pub total_variable_cost_usd_per_t: Rat,
    pub digest_hex: String,
}

/// Pueblo Viejo mining and TSF sustaining capital differentials (`Tables 15-2 & 15-5`, `FACT E665`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PuebloViejoMiningAndTsfCosts {
    pub ore_mining_usd_per_t: Rat,
    pub waste_mining_usd_per_t: Rat,
    pub incremental_ore_mining_usd_per_t: Rat,
    pub ore_tsf_sustaining_usd_per_t: Rat,
    pub waste_tsf_sustaining_usd_per_t: Rat,
    pub incremental_ore_tsf_usd_per_t: Rat,
}

impl PuebloViejoMiningAndTsfCosts {
    /// Exact Table 15-2 & Table 15-5 values (`FACT E665`):
    /// ore mining `3.20`, waste mining `3.68` -> incremental ore mining `-0.48 US$/t`;
    /// TSF sustaining ore `5.96`, waste `2.25` -> incremental ore TSF `+3.71 US$/t`.
    pub fn table_15_2_and_15_5_e665() -> Result<Self, Refusal> {
        let ore_m = rat(320, 100)?;
        let waste_m = rat(368, 100)?;
        let ore_t = rat(596, 100)?;
        let waste_t = rat(225, 100)?;
        Ok(Self {
            ore_mining_usd_per_t: ore_m,
            waste_mining_usd_per_t: waste_m,
            incremental_ore_mining_usd_per_t: r_sub(ore_m, waste_m)?,
            ore_tsf_sustaining_usd_per_t: ore_t,
            waste_tsf_sustaining_usd_per_t: waste_t,
            incremental_ore_tsf_usd_per_t: r_sub(ore_t, waste_t)?,
        })
    }
}

/// One ore parcel offered to Pueblo Viejo's `Direct POX` vs `Flotation + POX` route-split LP (`E265`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoxSplitParcel {
    pub parcel_id: String,
    pub available_dry_tonnes: Rat,
    /// Total sulphur as a weight fraction in `(0, 1]` (`G-UNIT-4`, e.g. `0.0904`).
    pub sulfur_fraction: Rat,
    /// Fraction of sulphur reporting to flotation concentrate `eta_S` in `(0, 1]` sent to POX.
    pub float_sulfur_recovery_eta_s: Rat,
    /// Concentrate mass pull fraction in `(0, 1]` sent from flotation into POX autoclaves.
    pub float_mass_pull: Rat,
    /// Net variable contribution per dry tonne of feed on `Direct POX` route.
    pub direct_pox_margin_usd_per_t: Rat,
    /// Net variable contribution per dry tonne of feed on `Flotation + POX` route.
    pub float_pox_margin_usd_per_t: Rat,
}

/// Multi-parcel Pueblo Viejo dynamic `Direct POX` vs `Flotation + POX` split request (`BD-319`, §15.6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoxSplitScenario {
    pub scenario_id: String,
    /// Autoclave sulphur oxidation capacity `Cap_S` in dry tonnes of sulphur (`> 0`).
    pub autoclave_sulfur_cap_t: Rat,
    /// Autoclave total solids feed capacity in dry tonnes (`> 0`).
    pub autoclave_solids_cap_t: Rat,
    /// Optional flotation concentrator feed capacity in dry tonnes (`> 0`).
    pub flotation_feed_cap_t: Option<Rat>,
    pub parcels: Vec<PoxSplitParcel>,
}

/// Per-parcel route split allocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoxParcelSplit {
    pub parcel_id: String,
    pub direct_pox_tonnes: Rat,
    pub float_pox_tonnes: Rat,
    pub unallocated_tonnes: Rat,
}

/// Exact Pueblo Viejo dynamic route-split solution compared against the all-Flotation+POX baseline (`E265`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoxSplitResult {
    pub scenario_id: String,
    pub parcel_splits: Vec<PoxParcelSplit>,
    pub total_direct_pox_tonnes: Rat,
    pub total_float_pox_tonnes: Rat,
    pub autoclave_sulfur_used_t: Rat,
    pub autoclave_solids_used_t: Rat,
    pub dynamic_split_contribution_usd: Rat,
    /// Optimal contribution under the conservative TR restriction `x_direct == 0` (`E265`).
    pub float_only_baseline_contribution_usd: Rat,
    /// Nonnegative uplift `dynamic_split - float_only_baseline` from enabling dynamic routing.
    pub dynamic_split_uplift_usd: Rat,
    pub digest_hex: String,
}

/// Solve Pueblo Viejo's exact `Direct POX` vs `Flotation + POX` route-split LP (`BD-319`, §15.6, `E265`).
///
/// Enforces the autoclave sulphur balance:
/// `sum_s S_s * (x_{s,direct} + eta_{S,s} * x_{s,float}) <= Cap_S`
/// and compares against the conservative `Flotation + POX`-only baseline (`x_{s,direct} == 0`).
pub fn solve_pueblo_viejo_pox_split(
    scenario: &PoxSplitScenario,
) -> Result<PoxSplitResult, Refusal> {
    if !is_valid_id(&scenario.scenario_id)
        || scenario.autoclave_sulfur_cap_t.signum() <= 0
        || scenario.autoclave_solids_cap_t.signum() <= 0
        || scenario.parcels.is_empty()
        || scenario.parcels.len() > MAX_REFRACTORY_PARCELS
    {
        return Err(domain(format!(
            "POX split requires valid scenario_id, positive capacities, and 1..={MAX_REFRACTORY_PARCELS} parcels"
        )));
    }
    if let Some(fcap) = scenario.flotation_feed_cap_t
        && fcap.signum() <= 0
    {
        return Err(domain("flotation_feed_cap_t must be strictly positive"));
    }

    let mut seen = BTreeSet::new();
    for p in &scenario.parcels {
        if !is_valid_id(&p.parcel_id) || !seen.insert(p.parcel_id.as_str()) {
            return Err(domain(format!(
                "empty or duplicate POX split parcel_id '{}'",
                p.parcel_id
            )));
        }
        if r_cmp(p.sulfur_fraction, ONE)?.is_gt() {
            return Err(unit_refusal(format!(
                "G-UNIT-4 violation on parcel '{}': sulfur_fraction ({}) > 1.0",
                p.parcel_id,
                fmt_rat(p.sulfur_fraction)
            )));
        }
        if p.available_dry_tonnes.signum() < 0
            || p.sulfur_fraction.signum() <= 0
            || p.float_sulfur_recovery_eta_s.signum() <= 0
            || r_cmp(p.float_sulfur_recovery_eta_s, ONE)?.is_gt()
            || p.float_mass_pull.signum() <= 0
            || r_cmp(p.float_mass_pull, ONE)?.is_gt()
        {
            return Err(domain(format!(
                "invalid physical parameters on POX parcel '{}'",
                p.parcel_id
            )));
        }
    }

    let solve_with_direct = |allow_direct: bool| -> Result<(Vec<Rat>, Rat), Refusal> {
        let m = scenario.parcels.len();
        let n_vars = 2 * m; // [direct_0, float_0, direct_1, float_1, ...]
        let mut rows: Vec<Vec<Rat>> = Vec::new();
        let mut rhs: Vec<Rat> = Vec::new();

        // 1. Parcel availability: x_d + x_f <= avail_s; if !allow_direct, also x_d <= 0.
        for (i, p) in scenario.parcels.iter().enumerate() {
            let mut row = vec![ZERO; n_vars];
            row[2 * i] = ONE;
            row[2 * i + 1] = ONE;
            rows.push(row);
            rhs.push(p.available_dry_tonnes);
            if !allow_direct {
                let mut drow = vec![ZERO; n_vars];
                drow[2 * i] = ONE;
                rows.push(drow);
                rhs.push(ZERO);
            }
        }

        // 2. Autoclave sulphur cap: sum S_s * (x_d + eta_S * x_f) <= Cap_S
        let mut s_row = vec![ZERO; n_vars];
        for (i, p) in scenario.parcels.iter().enumerate() {
            s_row[2 * i] = p.sulfur_fraction;
            s_row[2 * i + 1] = r_mul(p.sulfur_fraction, p.float_sulfur_recovery_eta_s)?;
        }
        rows.push(s_row);
        rhs.push(scenario.autoclave_sulfur_cap_t);

        // 3. Autoclave solids cap: sum (x_d + mass_pull * x_f) <= Cap_solids
        let mut sol_row = vec![ZERO; n_vars];
        for (i, p) in scenario.parcels.iter().enumerate() {
            sol_row[2 * i] = ONE;
            sol_row[2 * i + 1] = p.float_mass_pull;
        }
        rows.push(sol_row);
        rhs.push(scenario.autoclave_solids_cap_t);

        // 4. Optional flotation mill feed cap: sum x_f <= Cap_float
        if let Some(fcap) = scenario.flotation_feed_cap_t {
            let mut f_row = vec![ZERO; n_vars];
            for i in 0..m {
                f_row[2 * i + 1] = ONE;
            }
            rows.push(f_row);
            rhs.push(fcap);
        }

        let mut obj = Vec::with_capacity(n_vars);
        for p in &scenario.parcels {
            obj.push(p.direct_pox_margin_usd_per_t);
            obj.push(p.float_pox_margin_usd_per_t);
        }

        let opt = match maximize_nonnegative(&rows, &rhs, &obj) {
            Ok(sol) => sol,
            Err(LinearMaximumError::Infeasible) => {
                return Err(domain("POX route-split LP unexpectedly infeasible"));
            }
            Err(LinearMaximumError::Uncertified(reason)) => return Err(numerical(reason)),
        };
        let vars = if opt.objective == ZERO {
            vec![ZERO; n_vars]
        } else {
            opt.variables
        };
        Ok((vars, opt.objective))
    };

    let (dyn_vars, dyn_obj) = solve_with_direct(true)?;
    let (_base_vars, base_obj) = solve_with_direct(false)?;
    let uplift = r_sub(dyn_obj, base_obj)?;

    let mut parcel_splits = Vec::with_capacity(scenario.parcels.len());
    let mut total_direct = ZERO;
    let mut total_float = ZERO;
    let mut s_used = ZERO;
    let mut sol_used = ZERO;

    for (i, p) in scenario.parcels.iter().enumerate() {
        let xd = dyn_vars[2 * i];
        let xf = dyn_vars[2 * i + 1];
        let unalloc = r_sub(p.available_dry_tonnes, r_add(xd, xf)?)?;
        total_direct = r_add(total_direct, xd)?;
        total_float = r_add(total_float, xf)?;
        s_used = r_add(
            s_used,
            r_mul(
                p.sulfur_fraction,
                r_add(xd, r_mul(p.float_sulfur_recovery_eta_s, xf)?)?,
            )?,
        )?;
        sol_used = r_add(sol_used, r_add(xd, r_mul(p.float_mass_pull, xf)?)?)?;
        parcel_splits.push(PoxParcelSplit {
            parcel_id: p.parcel_id.clone(),
            direct_pox_tonnes: xd,
            float_pox_tonnes: xf,
            unallocated_tonnes: unalloc,
        });
    }

    let mut enc = Encoder::new_frame(*b"POXS", 1);
    enc.put_str(&scenario.scenario_id);
    enc_rat(&mut enc, dyn_obj);
    enc_rat(&mut enc, base_obj);
    enc_rat(&mut enc, s_used);
    for ps in &parcel_splits {
        enc.put_str(&ps.parcel_id);
        enc_rat(&mut enc, ps.direct_pox_tonnes);
        enc_rat(&mut enc, ps.float_pox_tonnes);
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(PoxSplitResult {
        scenario_id: scenario.scenario_id.clone(),
        parcel_splits,
        total_direct_pox_tonnes: total_direct,
        total_float_pox_tonnes: total_float,
        autoclave_sulfur_used_t: s_used,
        autoclave_solids_used_t: sol_used,
        dynamic_split_contribution_usd: dyn_obj,
        float_only_baseline_contribution_usd: base_obj,
        dynamic_split_uplift_usd: uplift,
        digest_hex,
    })
}

// ============================================================================
// BD-319: Inter-Complex Haulage & Ownership-Mismatch Shadow Tolling Arcs
// ============================================================================

/// One ore supply parcel at a named mining complex with explicit ownership fraction (`E658, E663`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComplexSupplyParcel {
    pub parcel_id: String,
    pub complex_id: String,
    /// Issuer ownership interest fraction in `(0, 1]` (e.g. `1` for Fourmile, `615/1000` for NGM).
    pub ownership_fraction: Rat,
    pub available_dry_tonnes: Rat,
}

/// One processing plant destination at a named complex with explicit ownership fraction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComplexPlantDest {
    pub plant_id: String,
    pub complex_id: String,
    pub ownership_fraction: Rat,
    pub dry_tonnes_cap: Rat,
}

/// One inter-complex haulage and tolling arc `s -> p` (`BD-319`, §15.6 item 9, `E658, E663`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InterComplexArc {
    pub arc_id: String,
    pub parcel_id: String,
    pub plant_id: String,
    pub distance_km: Rat,
    /// Gross net smelter return minus processing cost before haulage and toll (`US$/t`).
    pub pre_haul_margin_usd_per_t: Rat,
    /// Inter-complex haulage cost `c^haul_{s->p}` (`>= 0`, `US$/t`).
    pub haul_cost_usd_per_t: Rat,
    /// Mandatory shadow toll `tau_{s->p}` whenever source and destination ownership fractions differ
    /// (e.g. 100% Barrick Fourmile milled in 61.5% NGM JV, `E658`). Refused if omitted across an
    /// ownership boundary!
    pub shadow_toll_usd_per_t: Option<Rat>,
}

/// Request to route ore parcels across mining complexes with haulage and shadow tolls (`BD-319`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InterComplexRoutingRequest {
    pub network_id: String,
    pub parcels: Vec<ComplexSupplyParcel>,
    pub plants: Vec<ComplexPlantDest>,
    pub arcs: Vec<InterComplexArc>,
}

/// Per-arc exact flow and cost decomposition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InterComplexArcFlow {
    pub arc_id: String,
    pub parcel_id: String,
    pub plant_id: String,
    pub crosses_ownership_boundary: bool,
    pub dry_tonnes: Rat,
    pub haul_cost_usd: Rat,
    pub shadow_toll_usd: Rat,
    pub net_contribution_usd: Rat,
}

/// Certified exact inter-complex haulage and shadow-tolling solution (`BD-319`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InterComplexRoutingResult {
    pub network_id: String,
    pub arc_flows: Vec<InterComplexArcFlow>,
    pub total_tonnes_routed: Rat,
    pub total_haul_cost_usd: Rat,
    pub total_shadow_toll_usd: Rat,
    pub total_net_contribution_usd: Rat,
    pub digest_hex: String,
}

/// Solve exact multi-complex haulage & ownership-boundary shadow-toll routing (`BD-319`, `E658, E663`).
///
/// Refuses (`FMINE-REF-202`) any arc connecting a parcel and plant with different ownership
/// fractions unless `shadow_toll_usd_per_t` is explicitly declared.
pub fn solve_inter_complex_routing(
    req: &InterComplexRoutingRequest,
) -> Result<InterComplexRoutingResult, Refusal> {
    if !is_valid_id(&req.network_id)
        || req.parcels.is_empty()
        || req.plants.is_empty()
        || req.arcs.is_empty()
        || req.arcs.len() > MAX_INTER_COMPLEX_ARCS
    {
        return Err(domain(format!(
            "inter-complex routing requires valid network_id, non-empty parcels/plants, and 1..={MAX_INTER_COMPLEX_ARCS} arcs"
        )));
    }

    let mut parcel_idx = BTreeMap::new();
    for (i, p) in req.parcels.iter().enumerate() {
        if !is_valid_id(&p.parcel_id)
            || !is_valid_id(&p.complex_id)
            || parcel_idx.insert(p.parcel_id.as_str(), i).is_some()
            || p.ownership_fraction.signum() <= 0
            || r_cmp(p.ownership_fraction, ONE)?.is_gt()
            || p.available_dry_tonnes.signum() < 0
        {
            return Err(domain(format!(
                "invalid or duplicate complex parcel '{}'",
                p.parcel_id
            )));
        }
    }

    let mut plant_idx = BTreeMap::new();
    for (j, pl) in req.plants.iter().enumerate() {
        if !is_valid_id(&pl.plant_id)
            || !is_valid_id(&pl.complex_id)
            || plant_idx.insert(pl.plant_id.as_str(), j).is_some()
            || pl.ownership_fraction.signum() <= 0
            || r_cmp(pl.ownership_fraction, ONE)?.is_gt()
            || pl.dry_tonnes_cap.signum() <= 0
        {
            return Err(domain(format!(
                "invalid or duplicate complex plant '{}'",
                pl.plant_id
            )));
        }
    }

    let n_arcs = req.arcs.len();
    let mut seen_arcs = BTreeSet::new();
    let mut arc_endpoints = Vec::with_capacity(n_arcs);
    let mut arc_crosses = Vec::with_capacity(n_arcs);
    let mut arc_tolls = Vec::with_capacity(n_arcs);
    let mut obj = Vec::with_capacity(n_arcs);

    for arc in &req.arcs {
        if !is_valid_id(&arc.arc_id)
            || !seen_arcs.insert(arc.arc_id.as_str())
            || arc.distance_km.signum() < 0
            || arc.haul_cost_usd_per_t.signum() < 0
        {
            return Err(domain(format!(
                "invalid or duplicate inter-complex arc '{}'",
                arc.arc_id
            )));
        }
        let &pi = parcel_idx.get(arc.parcel_id.as_str()).ok_or_else(|| {
            domain(format!(
                "arc '{}' references unknown parcel '{}'",
                arc.arc_id, arc.parcel_id
            ))
        })?;
        let &pj = plant_idx.get(arc.plant_id.as_str()).ok_or_else(|| {
            domain(format!(
                "arc '{}' references unknown plant '{}'",
                arc.arc_id, arc.plant_id
            ))
        })?;
        let crosses = req.parcels[pi].ownership_fraction != req.plants[pj].ownership_fraction;
        let toll = match (crosses, arc.shadow_toll_usd_per_t) {
            (true, None) => {
                return Err(not_observable(format!(
                    "arc '{}' crosses ownership boundary ({} -> {}) without a declared shadow_toll_usd_per_t (E658)",
                    arc.arc_id,
                    fmt_rat(req.parcels[pi].ownership_fraction),
                    fmt_rat(req.plants[pj].ownership_fraction)
                )));
            }
            (_, Some(t)) => {
                if t.signum() < 0 {
                    return Err(domain(format!(
                        "arc '{}' shadow_toll_usd_per_t must be nonnegative",
                        arc.arc_id
                    )));
                }
                t
            }
            (false, None) => ZERO,
        };
        let net_margin = r_sub(
            r_sub(arc.pre_haul_margin_usd_per_t, arc.haul_cost_usd_per_t)?,
            toll,
        )?;
        arc_endpoints.push((pi, pj));
        arc_crosses.push(crosses);
        arc_tolls.push(toll);
        obj.push(net_margin);
    }

    let mut rows: Vec<Vec<Rat>> = Vec::with_capacity(req.parcels.len() + req.plants.len());
    let mut rhs: Vec<Rat> = Vec::with_capacity(req.parcels.len() + req.plants.len());

    // Parcel supply caps.
    for (pi, p) in req.parcels.iter().enumerate() {
        let mut row = vec![ZERO; n_arcs];
        for (a, &(ep_p, _)) in arc_endpoints.iter().enumerate() {
            if ep_p == pi {
                row[a] = ONE;
            }
        }
        rows.push(row);
        rhs.push(p.available_dry_tonnes);
    }

    // Plant throughput caps.
    for (pj, pl) in req.plants.iter().enumerate() {
        let mut row = vec![ZERO; n_arcs];
        for (a, &(_, ep_pl)) in arc_endpoints.iter().enumerate() {
            if ep_pl == pj {
                row[a] = ONE;
            }
        }
        rows.push(row);
        rhs.push(pl.dry_tonnes_cap);
    }

    let opt = match maximize_nonnegative(&rows, &rhs, &obj) {
        Ok(sol) => sol,
        Err(LinearMaximumError::Infeasible) => {
            return Err(domain("inter-complex routing LP unexpectedly infeasible"));
        }
        Err(LinearMaximumError::Uncertified(reason)) => return Err(numerical(reason)),
    };

    let idle = opt.objective == ZERO;
    let mut arc_flows = Vec::with_capacity(n_arcs);
    let mut total_tonnes = ZERO;
    let mut total_haul = ZERO;
    let mut total_toll = ZERO;

    let mut enc = Encoder::new_frame(*b"ICRT", 1);
    enc.put_str(&req.network_id);
    enc_rat(&mut enc, opt.objective);

    for (a, arc) in req.arcs.iter().enumerate() {
        let qty = if idle { ZERO } else { opt.variables[a] };
        let haul = r_mul(qty, arc.haul_cost_usd_per_t)?;
        let toll = r_mul(qty, arc_tolls[a])?;
        let contrib = r_mul(qty, obj[a])?;
        total_tonnes = r_add(total_tonnes, qty)?;
        total_haul = r_add(total_haul, haul)?;
        total_toll = r_add(total_toll, toll)?;
        enc.put_str(&arc.arc_id);
        enc_rat(&mut enc, qty);
        enc_rat(&mut enc, contrib);
        arc_flows.push(InterComplexArcFlow {
            arc_id: arc.arc_id.clone(),
            parcel_id: arc.parcel_id.clone(),
            plant_id: arc.plant_id.clone(),
            crosses_ownership_boundary: arc_crosses[a],
            dry_tonnes: qty,
            haul_cost_usd: haul,
            shadow_toll_usd: toll,
            net_contribution_usd: contrib,
        });
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(InterComplexRoutingResult {
        network_id: req.network_id.clone(),
        arc_flows,
        total_tonnes_routed: total_tonnes,
        total_haul_cost_usd: total_haul,
        total_shadow_toll_usd: total_toll,
        total_net_contribution_usd: opt.objective,
        digest_hex,
    })
}
