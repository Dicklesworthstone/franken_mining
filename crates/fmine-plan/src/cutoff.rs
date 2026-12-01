//! Determinism: BitwisePortable
//! Fixed-point cut-off grade solver `g = cost / (net_price * R(g))` with explicit metric-tonne vs
//! short-ton unit basis (`E182–E184`) and Lane's three closed-form cut-offs (`BD-306`, plan §15.6).

use fmine_core::det::exp;
use fmine_evidence::{Refusal, RefusalCode};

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
    Constant(f64),
    /// Exponential saturation `R(g) = a - b * exp(-k * g)` (fractions, `g` in g/t).
    ExponentialSaturation { a: f64, b: f64, k_per_gpt: f64 },
    /// Hyperbolic tail-loss `R(g) = a - b / g` (fractions, `g` in g/t).
    Hyperbolic { a: f64, b_gpt: f64 },
}

impl RecoveryCurveModel {
    fn eval(self, g_gpt: f64) -> Result<f64, Refusal> {
        if !g_gpt.is_finite() || g_gpt <= 0.0 {
            return Err(domain_err("fmine-plan::cutoff: grade must be > 0"));
        }
        let r = match self {
            Self::Constant(r) => r,
            Self::ExponentialSaturation { a, b, k_per_gpt } => a - b * exp(-k_per_gpt * g_gpt),
            Self::Hyperbolic { a, b_gpt } => a - b_gpt / g_gpt,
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
    pub total_cost_usd_per_mass_unit: f64,
    /// Metal price (USD / troy oz).
    pub metal_price_usd_per_oz: f64,
    /// Refining + selling cost (USD / troy oz).
    pub refining_cost_usd_per_oz: f64,
    /// Ad valorem royalty fraction in `[0, 1)`.
    pub royalty_fraction: f64,
    /// Payable fraction in `(0, 1]`.
    pub payable_fraction: f64,
    pub recovery_model: RecoveryCurveModel,
    /// Initial seed grade (g/t).
    pub initial_guess_gpt: f64,
    pub tolerance_gpt: f64,
    pub max_iterations: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FixedPointCutoffReport {
    pub site_label: String,
    pub cost_usd_per_metric_tonne: f64,
    pub cost_usd_per_short_ton: f64,
    pub net_realizable_usd_per_oz: f64,
    pub cutoff_grade_gpt: f64,
    pub cutoff_grade_opt: f64,
    pub recovery_at_cutoff: f64,
    pub iterations: usize,
    pub residual_gpt: f64,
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
    check_pos(
        input.total_cost_usd_per_mass_unit,
        "total_cost_usd_per_mass_unit",
    )?;
    check_pos(input.metal_price_usd_per_oz, "metal_price_usd_per_oz")?;
    check_nonneg(input.refining_cost_usd_per_oz, "refining_cost_usd_per_oz")?;
    if !input.royalty_fraction.is_finite() || !(0.0..1.0).contains(&input.royalty_fraction) {
        return Err(domain_err(
            "fmine-plan::cutoff: royalty_fraction must lie in [0, 1)",
        ));
    }
    if !input.payable_fraction.is_finite()
        || input.payable_fraction <= 0.0
        || input.payable_fraction > 1.0
    {
        return Err(domain_err(
            "fmine-plan::cutoff: payable_fraction must lie in (0, 1]",
        ));
    }
    check_pos(input.initial_guess_gpt, "initial_guess_gpt")?;
    check_pos(input.tolerance_gpt, "tolerance_gpt")?;
    if input.max_iterations == 0 || input.max_iterations > 1_000 {
        return Err(domain_err(
            "fmine-plan::cutoff: max_iterations must lie in 1..=1000",
        ));
    }

    let (cost_usd_per_metric_tonne, cost_usd_per_short_ton) = match input.cost_mass_basis {
        MassBasis::MetricTonne => (
            input.total_cost_usd_per_mass_unit,
            input.total_cost_usd_per_mass_unit * METRIC_TONNES_PER_SHORT_TON,
        ),
        MassBasis::ShortTon => (
            input.total_cost_usd_per_mass_unit / METRIC_TONNES_PER_SHORT_TON,
            input.total_cost_usd_per_mass_unit,
        ),
    };

    let net_realizable_usd_per_oz = (input.metal_price_usd_per_oz - input.refining_cost_usd_per_oz)
        * input.payable_fraction
        * (1.0 - input.royalty_fraction);
    if !net_realizable_usd_per_oz.is_finite() || net_realizable_usd_per_oz <= 0.0 {
        return Err(domain_err(
            "fmine-plan::cutoff: net realizable price per oz must be strictly positive",
        ));
    }
    let net_usd_per_gram = net_realizable_usd_per_oz / GRAMS_PER_TROY_OZ;

    let mut g = input.initial_guess_gpt;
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
        if residual_gpt <= input.tolerance_gpt {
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
        cost_usd_per_metric_tonne,
        cost_usd_per_short_ton,
        net_realizable_usd_per_oz,
        cutoff_grade_gpt: g,
        cutoff_grade_opt: g / GPT_PER_OPT,
        recovery_at_cutoff,
        iterations,
        residual_gpt,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Lane's three closed-form capacity-limited cut-offs (`g_m`, `g_h`, `g_k`, plan §15.6).
#[derive(Debug, Clone, PartialEq)]
pub struct LaneCutoffInput {
    /// Processing variable cost `h` (USD/t ore).
    pub processing_cost_usd_per_t: f64,
    /// Price `p` (USD/oz).
    pub metal_price_usd_per_oz: f64,
    /// Selling/refining cost `k` (USD/oz).
    pub selling_cost_usd_per_oz: f64,
    /// Metallurgical recovery `y` in `(0, 1]`.
    pub recovery: f64,
    /// Annual fixed cost `f` (USD/yr).
    pub fixed_cost_usd_per_yr: f64,
    /// Discount rate `delta` (fraction/yr).
    pub discount_rate: f64,
    /// Remaining mine NPV `V` (USD) for opportunity cost `F = delta * V`.
    pub remaining_npv_usd: f64,
    /// Annual mill capacity `H` (t/yr).
    pub mill_capacity_t_per_yr: f64,
    /// Annual market/refining capacity `K` (oz/yr).
    pub market_capacity_oz_per_yr: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LaneCutoffReport {
    pub opportunity_cost_usd_per_yr: f64,
    /// Mine-limited marginal cut-off `g_m` (g/t).
    pub g_mine_gpt: f64,
    /// Mill-limited cut-off `g_h` (g/t), carrying `(f + F) / H`.
    pub g_mill_gpt: f64,
    /// Market-limited cut-off `g_k` (g/t), carrying `(f + F) / K`.
    pub g_market_gpt: f64,
    /// Implied Lane mill-hour / mill-tonne dual `(f + F) / H` (USD/t).
    pub mill_opportunity_dual_usd_per_t: f64,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Compute Lane's `(g_m, g_h, g_k)` closed-form cut-offs and mill opportunity dual (§15.6).
pub fn evaluate_lane_cutoffs(input: &LaneCutoffInput) -> Result<LaneCutoffReport, Refusal> {
    check_pos(input.processing_cost_usd_per_t, "processing_cost_usd_per_t")?;
    check_pos(input.metal_price_usd_per_oz, "metal_price_usd_per_oz")?;
    check_nonneg(input.selling_cost_usd_per_oz, "selling_cost_usd_per_oz")?;
    if !input.recovery.is_finite() || input.recovery <= 0.0 || input.recovery > 1.0 {
        return Err(domain_err(
            "fmine-plan::cutoff: recovery must lie in (0, 1]",
        ));
    }
    check_nonneg(input.fixed_cost_usd_per_yr, "fixed_cost_usd_per_yr")?;
    check_nonneg(input.discount_rate, "discount_rate")?;
    check_nonneg(input.remaining_npv_usd, "remaining_npv_usd")?;
    check_pos(input.mill_capacity_t_per_yr, "mill_capacity_t_per_yr")?;
    check_pos(input.market_capacity_oz_per_yr, "market_capacity_oz_per_yr")?;

    let net_oz = input.metal_price_usd_per_oz - input.selling_cost_usd_per_oz;
    if net_oz <= 0.0 {
        return Err(domain_err(
            "fmine-plan::cutoff: p - k must be strictly positive",
        ));
    }
    let f_opp = input.discount_rate * input.remaining_npv_usd;
    let mill_dual = (input.fixed_cost_usd_per_yr + f_opp) / input.mill_capacity_t_per_yr;
    let market_dual = (input.fixed_cost_usd_per_yr + f_opp) / input.market_capacity_oz_per_yr;
    if net_oz <= market_dual {
        return Err(domain_err(
            "fmine-plan::cutoff: market-limited denominator p - k - (f+F)/K must be positive",
        ));
    }

    let net_g = net_oz / GRAMS_PER_TROY_OZ;
    let net_market_g = (net_oz - market_dual) / GRAMS_PER_TROY_OZ;

    let g_mine_gpt = input.processing_cost_usd_per_t / (net_g * input.recovery);
    let g_mill_gpt = (input.processing_cost_usd_per_t + mill_dual) / (net_g * input.recovery);
    let g_market_gpt = input.processing_cost_usd_per_t / (net_market_g * input.recovery);

    Ok(LaneCutoffReport {
        opportunity_cost_usd_per_yr: f_opp,
        g_mine_gpt,
        g_mill_gpt,
        g_market_gpt,
        mill_opportunity_dual_usd_per_t: mill_dual,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}
