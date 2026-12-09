//! Determinism: BitwisePortable
//! Fixed-point cut-off grade solver `g = cost / (net_price * R(g))` with explicit metric-tonne vs
//! short-ton unit basis (`E182–E184`) and Lane's three closed-form cut-offs (`BD-306`, plan §15.6).

use fmine_core::det::exp;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::{Neutral, Qty};

use crate::{
    Fraction, GramsPerTonne, OuncesPerShortTon, OuncesPerYear, RatePerYear, TonnesPerYear, Usd,
    UsdPerMassUnit, UsdPerOz, UsdPerShortTon, UsdPerTonne, UsdPerYear,
};

/// Exact statutory grams per troy ounce.
pub const GRAMS_PER_TROY_OZ: f64 = 31.103_476_8;
/// Exact metric tonnes per US short ton (`2000 lb * 0.45359237 kg/lb / 1000`).
pub const METRIC_TONNES_PER_SHORT_TON: f64 = 0.907_184_74;
/// Exact grams per tonne equal to 1 troy ounce per short ton (`240/7 = 34.285714...`).
pub const GPT_PER_OPT: f64 = 240.0 / 7.0;

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

fn check_pos(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v <= 0.0 {
        return Err(domain_err(format!(
            "fmine-plan::cutoff: {field} ({v}) must be finite and strictly positive"
        )));
    }
    Ok(())
}

fn check_nonneg(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v < 0.0 {
        return Err(domain_err(format!(
            "fmine-plan::cutoff: {field} ({v}) must be finite and non-negative"
        )));
    }
    Ok(())
}

/// Explicit mass basis for unit costs (`E183` Cortez `$/t` vs `$/st` guard).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MassBasis {
    MetricTonne,
    ShortTon,
}

/// Grade-dependent metallurgical recovery model `R(g) ∈ (0, 1]` where `g` is in g/t.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RecoveryCurveModel {
    /// Constant recovery fraction `r ∈ (0, 1]`.
    Constant(Qty<Fraction>),
    /// Exponential saturation `R(g) = a - b * exp(-k * g)` (fractions, `g` in g/t).
    ExponentialSaturation {
        a: Qty<Fraction>,
        b: Qty<Fraction>,
        k_per_gpt: Qty<Neutral>,
    },
    /// Hyperbolic tail-loss `R(g) = a - b / g` (fractions, `g` in g/t).
    Hyperbolic {
        a: Qty<Fraction>,
        b_gpt: Qty<GramsPerTonne>,
    },
}

impl RecoveryCurveModel {
    fn eval(self, g_gpt: f64) -> Result<f64, Refusal> {
        if !g_gpt.is_finite() || g_gpt <= 0.0 {
            return Err(domain_err("fmine-plan::cutoff: grade must be > 0"));
        }
        let r = match self {
            Self::Constant(r) => r.value(),
            Self::ExponentialSaturation { a, b, k_per_gpt } => {
                a.value() - b.value() * exp(-k_per_gpt.value() * g_gpt)
            }
            Self::Hyperbolic { a, b_gpt } => a.value() - b_gpt.value() / g_gpt,
        };
        if !r.is_finite() || !(0.0..=1.0).contains(&r) || r <= 0.0 {
            return Err(domain_err(format!(
                "fmine-plan::cutoff: recovery R({g_gpt:.4}) = {r:.6} lies outside (0, 1]"
            )));
        }
        Ok(r)
    }
}

/// Inputs to solve `g = cost_per_unit / (net_value_per_gram * R(g))` (`BD-306`, `E182–E184`).
#[derive(Debug, Clone, PartialEq)]
pub struct FixedPointCutoffInput {
    pub site_label: String,
    pub cost_mass_basis: MassBasis,
    /// Total incremental cost (mining + processing + G&A) in USD per `cost_mass_basis`.
    pub total_cost_usd_per_mass_unit: Qty<UsdPerMassUnit>,
    /// Metal price (USD / troy oz).
    pub metal_price_usd_per_oz: Qty<UsdPerOz>,
    /// Refining + selling cost (USD / troy oz).
    pub refining_cost_usd_per_oz: Qty<UsdPerOz>,
    /// Ad valorem royalty fraction in `[0, 1)`.
    pub royalty_fraction: Qty<Fraction>,
    /// Payable fraction in `(0, 1]`.
    pub payable_fraction: Qty<Fraction>,
    pub recovery_model: RecoveryCurveModel,
    /// Initial seed grade (g/t).
    pub initial_guess_gpt: Qty<GramsPerTonne>,
    pub tolerance_gpt: Qty<GramsPerTonne>,
    pub max_iterations: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FixedPointCutoffReport {
    pub site_label: String,
    pub cost_usd_per_metric_tonne: Qty<UsdPerTonne>,
    pub cost_usd_per_short_ton: Qty<UsdPerShortTon>,
    pub net_realizable_usd_per_oz: Qty<UsdPerOz>,
    pub cutoff_grade_gpt: Qty<GramsPerTonne>,
    pub cutoff_grade_opt: Qty<OuncesPerShortTon>,
    pub recovery_at_cutoff: Qty<Fraction>,
    pub iterations: usize,
    pub residual_gpt: Qty<GramsPerTonne>,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Solve fixed-point cut-off `g = cost_per_t / (net_usd_per_g * R(g))` with exact convergence check.
pub fn solve_fixed_point_cutoff(
    input: &FixedPointCutoffInput,
) -> Result<FixedPointCutoffReport, Refusal> {
    if input.site_label.trim().is_empty() {
        return Err(domain_err(
            "fmine-plan::cutoff: site_label must be non-empty",
        ));
    }
    let total_cost_usd_per_mass_unit = input.total_cost_usd_per_mass_unit.value();
    let metal_price_usd_per_oz = input.metal_price_usd_per_oz.value();
    let refining_cost_usd_per_oz = input.refining_cost_usd_per_oz.value();
    let royalty_fraction = input.royalty_fraction.value();
    let payable_fraction = input.payable_fraction.value();
    let initial_guess_gpt = input.initial_guess_gpt.value();
    let tolerance_gpt = input.tolerance_gpt.value();
    check_pos(total_cost_usd_per_mass_unit, "total_cost_usd_per_mass_unit")?;
    check_pos(metal_price_usd_per_oz, "metal_price_usd_per_oz")?;
    check_nonneg(refining_cost_usd_per_oz, "refining_cost_usd_per_oz")?;
    if !royalty_fraction.is_finite() || !(0.0..1.0).contains(&royalty_fraction) {
        return Err(domain_err(
            "fmine-plan::cutoff: royalty_fraction must lie in [0, 1)",
        ));
    }
    if !payable_fraction.is_finite() || payable_fraction <= 0.0 || payable_fraction > 1.0 {
        return Err(domain_err(
            "fmine-plan::cutoff: payable_fraction must lie in (0, 1]",
        ));
    }
    check_pos(initial_guess_gpt, "initial_guess_gpt")?;
    check_pos(tolerance_gpt, "tolerance_gpt")?;
    if input.max_iterations == 0 || input.max_iterations > 1_000 {
        return Err(domain_err(
            "fmine-plan::cutoff: max_iterations must lie in 1..=1000",
        ));
    }

    let (cost_usd_per_metric_tonne, cost_usd_per_short_ton) = match input.cost_mass_basis {
        MassBasis::MetricTonne => (
            total_cost_usd_per_mass_unit,
            total_cost_usd_per_mass_unit * METRIC_TONNES_PER_SHORT_TON,
        ),
        MassBasis::ShortTon => (
            total_cost_usd_per_mass_unit / METRIC_TONNES_PER_SHORT_TON,
            total_cost_usd_per_mass_unit,
        ),
    };

    let net_realizable_usd_per_oz = (metal_price_usd_per_oz - refining_cost_usd_per_oz)
        * payable_fraction
        * (1.0 - royalty_fraction);
    if !net_realizable_usd_per_oz.is_finite() || net_realizable_usd_per_oz <= 0.0 {
        return Err(domain_err(
            "fmine-plan::cutoff: net realizable price per oz must be strictly positive",
        ));
    }
    let net_usd_per_gram = net_realizable_usd_per_oz / GRAMS_PER_TROY_OZ;

    let mut g = initial_guess_gpt;
    let mut converged = false;
    let mut iterations = 0usize;
    let mut residual_gpt = f64::INFINITY;
    let mut recovery_at_cutoff = 0.0_f64;

    for iter in 1..=input.max_iterations {
        let r = input.recovery_model.eval(g)?;
        let g_next = cost_usd_per_metric_tonne / (net_usd_per_gram * r);
        if !g_next.is_finite() || g_next <= 0.0 {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "fmine-plan::cutoff: fixed-point iteration left positive domain",
            ));
        }
        residual_gpt = (g_next - g).abs();
        iterations = iter;
        g = g_next;
        recovery_at_cutoff = input.recovery_model.eval(g)?;
        if residual_gpt <= tolerance_gpt {
            converged = true;
            break;
        }
    }

    if !converged {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            format!(
                "fmine-plan::cutoff: fixed-point cut-off failed to converge in {} iterations (residual = {:.3e} g/t)",
                input.max_iterations, residual_gpt
            ),
        ));
    }

    Ok(FixedPointCutoffReport {
        site_label: input.site_label.clone(),
        cost_usd_per_metric_tonne: Qty::new(cost_usd_per_metric_tonne),
        cost_usd_per_short_ton: Qty::new(cost_usd_per_short_ton),
        net_realizable_usd_per_oz: Qty::new(net_realizable_usd_per_oz),
        cutoff_grade_gpt: Qty::new(g),
        cutoff_grade_opt: Qty::new(g / GPT_PER_OPT),
        recovery_at_cutoff: Qty::new(recovery_at_cutoff),
        iterations,
        residual_gpt: Qty::new(residual_gpt),
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Lane's three closed-form capacity-limited cut-offs (`g_m`, `g_h`, `g_k`, plan §15.6).
#[derive(Debug, Clone, PartialEq)]
pub struct LaneCutoffInput {
    /// Processing variable cost `h` (USD/t ore).
    pub processing_cost_usd_per_t: Qty<UsdPerTonne>,
    /// Price `p` (USD/oz).
    pub metal_price_usd_per_oz: Qty<UsdPerOz>,
    /// Selling/refining cost `k` (USD/oz).
    pub selling_cost_usd_per_oz: Qty<UsdPerOz>,
    /// Metallurgical recovery `y` in `(0, 1]`.
    pub recovery: Qty<Fraction>,
    /// Annual fixed cost `f` (USD/yr).
    pub fixed_cost_usd_per_yr: Qty<UsdPerYear>,
    /// Discount rate `delta` (fraction/yr).
    pub discount_rate: Qty<RatePerYear>,
    /// Remaining mine NPV `V` (USD) for opportunity cost `F = delta * V`.
    pub remaining_npv_usd: Qty<Usd>,
    /// Annual mill capacity `H` (t/yr).
    pub mill_capacity_t_per_yr: Qty<TonnesPerYear>,
    /// Annual market/refining capacity `K` (oz/yr).
    pub market_capacity_oz_per_yr: Qty<OuncesPerYear>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LaneCutoffReport {
    pub opportunity_cost_usd_per_yr: Qty<UsdPerYear>,
    /// Mine-limited marginal cut-off `g_m` (g/t).
    pub g_mine_gpt: Qty<GramsPerTonne>,
    /// Mill-limited cut-off `g_h` (g/t), carrying `(f + F) / H`.
    pub g_mill_gpt: Qty<GramsPerTonne>,
    /// Market-limited cut-off `g_k` (g/t), carrying `(f + F) / K`.
    pub g_market_gpt: Qty<GramsPerTonne>,
    /// Implied Lane mill-hour / mill-tonne dual `(f + F) / H` (USD/t).
    pub mill_opportunity_dual_usd_per_t: Qty<UsdPerTonne>,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Compute Lane's `(g_m, g_h, g_k)` closed-form cut-offs and mill opportunity dual (§15.6).
pub fn evaluate_lane_cutoffs(input: &LaneCutoffInput) -> Result<LaneCutoffReport, Refusal> {
    let processing_cost_usd_per_t = input.processing_cost_usd_per_t.value();
    let metal_price_usd_per_oz = input.metal_price_usd_per_oz.value();
    let selling_cost_usd_per_oz = input.selling_cost_usd_per_oz.value();
    let recovery = input.recovery.value();
    let fixed_cost_usd_per_yr = input.fixed_cost_usd_per_yr.value();
    let discount_rate = input.discount_rate.value();
    let remaining_npv_usd = input.remaining_npv_usd.value();
    let mill_capacity_t_per_yr = input.mill_capacity_t_per_yr.value();
    let market_capacity_oz_per_yr = input.market_capacity_oz_per_yr.value();
    check_pos(processing_cost_usd_per_t, "processing_cost_usd_per_t")?;
    check_pos(metal_price_usd_per_oz, "metal_price_usd_per_oz")?;
    check_nonneg(selling_cost_usd_per_oz, "selling_cost_usd_per_oz")?;
    if !recovery.is_finite() || recovery <= 0.0 || recovery > 1.0 {
        return Err(domain_err(
            "fmine-plan::cutoff: recovery must lie in (0, 1]",
        ));
    }
    check_nonneg(fixed_cost_usd_per_yr, "fixed_cost_usd_per_yr")?;
    check_nonneg(discount_rate, "discount_rate")?;
    check_nonneg(remaining_npv_usd, "remaining_npv_usd")?;
    check_pos(mill_capacity_t_per_yr, "mill_capacity_t_per_yr")?;
    check_pos(market_capacity_oz_per_yr, "market_capacity_oz_per_yr")?;

    let net_oz = metal_price_usd_per_oz - selling_cost_usd_per_oz;
    if net_oz <= 0.0 {
        return Err(domain_err(
            "fmine-plan::cutoff: p - k must be strictly positive",
        ));
    }
    let f_opp = discount_rate * remaining_npv_usd;
    let mill_dual = (fixed_cost_usd_per_yr + f_opp) / mill_capacity_t_per_yr;
    let market_dual = (fixed_cost_usd_per_yr + f_opp) / market_capacity_oz_per_yr;
    if net_oz <= market_dual {
        return Err(domain_err(
            "fmine-plan::cutoff: market-limited denominator p - k - (f+F)/K must be positive",
        ));
    }

    let net_g = net_oz / GRAMS_PER_TROY_OZ;
    let net_market_g = (net_oz - market_dual) / GRAMS_PER_TROY_OZ;

    let g_mine_gpt = processing_cost_usd_per_t / (net_g * recovery);
    let g_mill_gpt = (processing_cost_usd_per_t + mill_dual) / (net_g * recovery);
    let g_market_gpt = processing_cost_usd_per_t / (net_market_g * recovery);

    Ok(LaneCutoffReport {
        opportunity_cost_usd_per_yr: Qty::new(f_opp),
        g_mine_gpt: Qty::new(g_mine_gpt),
        g_mill_gpt: Qty::new(g_mill_gpt),
        g_market_gpt: Qty::new(g_market_gpt),
        mill_opportunity_dual_usd_per_t: Qty::new(mill_dual),
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}
