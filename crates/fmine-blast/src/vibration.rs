//! Determinism: BitwisePortable
//! Site-law peak particle velocity (`PPV = k * (D / sqrt(W))^(-beta)`), receptor charge-per-delay
//! limits at declared exceedance multipliers, and flyrock exclusion zone records (plan §16.3).
//!
//! Hard boundaries:
//! - FrankenMining computes and records exclusion zones; it NEVER clears a zone (`zone_cleared = false`).
//! - `execution_authorized` and `regulatory_compliance_claim` are permanently `false` (`INV-002`, `INV-011`).

use fmine_core::det::{exp, ln, sqrt};
use fmine_evidence::{Refusal, RefusalCode};

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

fn check_pos(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v <= 0.0 {
        return Err(domain_err(format!(
            "fmine-blast::vibration: {field} ({v}) must be finite and strictly positive"
        )));
    }
    Ok(())
}

/// One monitored blast vibration reading `(D, W, PPV)`.
#[derive(Debug, Clone, PartialEq)]
pub struct PpvObservation {
    pub blast_id: String,
    /// Horizontal distance `D` (m) from blast to geophone.
    pub distance_m: f64,
    /// Maximum instantaneous charge weight per delay `W` (kg).
    pub charge_per_delay_kg: f64,
    /// Measured peak particle velocity `PPV` (mm/s).
    pub ppv_mm_per_s: f64,
}

/// Input to fit log-log site law `ln(PPV) = ln(k) - beta * ln(D / sqrt(W))`.
#[derive(Debug, Clone, PartialEq)]
pub struct PpvSiteLawInput {
    pub monitor_id: String,
    pub observations: Vec<PpvObservation>,
}

/// Fitted PPV site-law parameters and residual log-standard-error.
#[derive(Debug, Clone, PartialEq)]
pub struct PpvSiteLawReport {
    pub monitor_id: String,
    pub sample_count: usize,
    pub site_constant_k: f64,
    pub attenuation_beta: f64,
    /// Unbiased residual standard deviation in `ln(PPV)` units (`n - 2` dof).
    pub log_residual_sd: f64,
    pub r_squared_log: f64,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Fit `PPV = k * (D / sqrt(W))^(-beta)` by log-log ordinary least squares.
pub fn fit_ppv_site_law(input: &PpvSiteLawInput) -> Result<PpvSiteLawReport, Refusal> {
    if input.monitor_id.trim().is_empty() {
        return Err(domain_err(
            "fmine-blast::vibration: monitor_id must be non-empty",
        ));
    }
    let n = input.observations.len();
    if n < 3 {
        return Err(domain_err(
            "fmine-blast::vibration: at least 3 observations are required to fit site law with residual variance",
        ));
    }

    let mut xs = Vec::with_capacity(n);
    let mut ys = Vec::with_capacity(n);
    for obs in &input.observations {
        check_pos(obs.distance_m, "distance_m")?;
        check_pos(obs.charge_per_delay_kg, "charge_per_delay_kg")?;
        check_pos(obs.ppv_mm_per_s, "ppv_mm_per_s")?;
        let sd = obs.distance_m / sqrt(obs.charge_per_delay_kg);
        xs.push(ln(sd));
        ys.push(ln(obs.ppv_mm_per_s));
    }

    let nf = n as f64;
    let x_mean = xs.iter().sum::<f64>() / nf;
    let y_mean = ys.iter().sum::<f64>() / nf;

    let mut sxx = 0.0_f64;
    let mut sxy = 0.0_f64;
    let mut syy = 0.0_f64;
    for (&x, &y) in xs.iter().zip(ys.iter()) {
        let dx = x - x_mean;
        let dy = y - y_mean;
        sxx += dx * dx;
        sxy += dx * dy;
        syy += dy * dy;
    }
    if sxx <= 1e-12 {
        return Err(domain_err(
            "fmine-blast::vibration: zero spread in scaled distance D / sqrt(W); slope not identifiable",
        ));
    }

    let slope = sxy / sxx;
    let intercept = y_mean - slope * x_mean;
    let beta = -slope;
    if !beta.is_finite() || beta <= 0.0 {
        return Err(domain_err(format!(
            "fmine-blast::vibration: fitted attenuation exponent beta = {beta:.4} must be strictly positive"
        )));
    }
    let site_constant_k = exp(intercept);

    let mut sse = 0.0_f64;
    for (&x, &y) in xs.iter().zip(ys.iter()) {
        let resid = y - (intercept + slope * x);
        sse += resid * resid;
    }
    let log_residual_sd = sqrt(sse / ((n - 2) as f64));
    let r_squared_log = if syy > 1e-12 {
        (1.0 - sse / syy).clamp(0.0, 1.0)
    } else {
        1.0
    };

    Ok(PpvSiteLawReport {
        monitor_id: input.monitor_id.clone(),
        sample_count: n,
        site_constant_k,
        attenuation_beta: beta,
        log_residual_sd,
        r_squared_log,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Input for computing maximum instantaneous charge per delay at a sensitive receptor.
#[derive(Debug, Clone, PartialEq)]
pub struct ChargeLimitInput {
    pub receptor_id: String,
    pub policy_standard_label: String,
    pub distance_m: f64,
    pub ppv_limit_mm_per_s: f64,
    pub site_law: PpvSiteLawReport,
    /// Policy upper-bound z-multiplier on `log_residual_sd` (e.g. `1.64485` for 95% one-sided).
    pub upper_quantile_z: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChargeDelayLimitReport {
    pub receptor_id: String,
    pub policy_standard_label: String,
    pub upper_k_effective: f64,
    pub max_charge_per_delay_kg: f64,
    pub predicted_median_ppv_at_max_charge_mm_per_s: f64,
    pub predicted_upper_ppv_at_max_charge_mm_per_s: f64,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Invert upper-bound PPV site law to compute maximum charge weight per delay `W_max` (kg).
pub fn evaluate_charge_delay_limit(
    input: &ChargeLimitInput,
) -> Result<ChargeDelayLimitReport, Refusal> {
    if input.receptor_id.trim().is_empty() || input.policy_standard_label.trim().is_empty() {
        return Err(domain_err(
            "fmine-blast::vibration: receptor_id and policy_standard_label must be non-empty",
        ));
    }
    check_pos(input.distance_m, "distance_m")?;
    check_pos(input.ppv_limit_mm_per_s, "ppv_limit_mm_per_s")?;
    check_pos(input.site_law.site_constant_k, "site_constant_k")?;
    check_pos(input.site_law.attenuation_beta, "attenuation_beta")?;
    if !input.site_law.log_residual_sd.is_finite() || input.site_law.log_residual_sd < 0.0 {
        return Err(domain_err(
            "fmine-blast::vibration: log_residual_sd must be finite and non-negative",
        ));
    }
    if !input.upper_quantile_z.is_finite() || input.upper_quantile_z < 0.0 {
        return Err(domain_err(
            "fmine-blast::vibration: upper_quantile_z must be finite and non-negative",
        ));
    }

    let k_upper = input.site_law.site_constant_k
        * exp(input.upper_quantile_z * input.site_law.log_residual_sd);
    // PPV_upper = k_upper * (D / sqrt(W))^(-beta) = PPV_limit
    // => D / sqrt(W) = (k_upper / PPV_limit)^(1 / beta)
    // => W_max = (D / SD_min)^2
    let sd_min = exp(ln(k_upper / input.ppv_limit_mm_per_s) / input.site_law.attenuation_beta);
    let ratio = input.distance_m / sd_min;
    let max_charge_per_delay_kg = ratio * ratio;

    let median_ppv =
        input.site_law.site_constant_k * exp(-input.site_law.attenuation_beta * ln(sd_min));
    let upper_ppv = k_upper * exp(-input.site_law.attenuation_beta * ln(sd_min));

    Ok(ChargeDelayLimitReport {
        receptor_id: input.receptor_id.clone(),
        policy_standard_label: input.policy_standard_label.clone(),
        upper_k_effective: k_upper,
        max_charge_per_delay_kg,
        predicted_median_ppv_at_max_charge_mm_per_s: median_ppv,
        predicted_upper_ppv_at_max_charge_mm_per_s: upper_ppv,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Flyrock exclusion-zone computation input (policy data; never clears a zone, plan §16.3).
#[derive(Debug, Clone, PartialEq)]
pub struct FlyrockExclusionInput {
    pub blast_id: String,
    pub policy_pack_id: String,
    /// Empirical site throw constant `k_fly` (m * mm^(-2/3) * m^(4/3), Richards–Moore scale).
    pub site_throw_constant: f64,
    pub hole_diameter_mm: f64,
    pub minimum_burden_or_stemming_m: f64,
    pub personnel_factor_of_margin: f64,
    pub equipment_factor_of_margin: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FlyrockExclusionReport {
    pub blast_id: String,
    pub policy_pack_id: String,
    pub nominal_max_throw_m: f64,
    pub personnel_exclusion_radius_m: f64,
    pub equipment_exclusion_radius_m: f64,
    /// Permanently `false` (plan §16.3: FrankenMining computes and records zones; never clears them).
    pub zone_cleared: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Compute policy-parameterized flyrock exclusion radii; permanently keeps `zone_cleared = false`.
pub fn evaluate_flyrock_exclusion(
    input: &FlyrockExclusionInput,
) -> Result<FlyrockExclusionReport, Refusal> {
    if input.blast_id.trim().is_empty() || input.policy_pack_id.trim().is_empty() {
        return Err(domain_err(
            "fmine-blast::vibration: blast_id and policy_pack_id must be non-empty",
        ));
    }
    check_pos(input.site_throw_constant, "site_throw_constant")?;
    check_pos(input.hole_diameter_mm, "hole_diameter_mm")?;
    check_pos(
        input.minimum_burden_or_stemming_m,
        "minimum_burden_or_stemming_m",
    )?;
    check_pos(
        input.personnel_factor_of_margin,
        "personnel_factor_of_margin",
    )?;
    check_pos(
        input.equipment_factor_of_margin,
        "equipment_factor_of_margin",
    )?;
    if input.personnel_factor_of_margin < 1.0 || input.equipment_factor_of_margin < 1.0 {
        return Err(domain_err(
            "fmine-blast::vibration: exclusion factors of margin must be >= 1.0",
        ));
    }

    // Richards–Moore scaling: L_max = (k_fly^2 / g) * (sqrt(d_mm) / B_m)^2.6
    // simplified deterministic form: k_fly * (d_mm^(2/3)) / (B_m^(4/3))
    let nominal_max_throw_m = input.site_throw_constant
        * exp((2.0 / 3.0) * ln(input.hole_diameter_mm))
        / exp((4.0 / 3.0) * ln(input.minimum_burden_or_stemming_m));
    let personnel_exclusion_radius_m = nominal_max_throw_m * input.personnel_factor_of_margin;
    let equipment_exclusion_radius_m = nominal_max_throw_m * input.equipment_factor_of_margin;

    Ok(FlyrockExclusionReport {
        blast_id: input.blast_id.clone(),
        policy_pack_id: input.policy_pack_id.clone(),
        nominal_max_throw_m,
        personnel_exclusion_radius_m,
        equipment_exclusion_radius_m,
        zone_cleared: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}
