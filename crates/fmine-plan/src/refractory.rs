//! Determinism: BitwisePortable
//! Carlin refractory metallurgy and campaigning (`BD-319`, plan §15.6):
//! - Four Corners roaster affine `(g, As)` recovery (`Table 13-16`, `E661`).
//! - Goldstrike roaster 2nd-order Jensen curvature correction (`Table 13-12`, `E660`).
//! - Goldstrike autoclave alkaline/acidic campaign DP mode-switching (`Tables 13-9..13-14`, `E659`).

use fmine_core::codec::Encoder;
use fmine_core::det::exp;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::{Dry, Mass, Neutral, Qty};

use crate::cutoff::GPT_PER_OPT;
use crate::{Fraction, GramsPerTonne, OuncesPerShortTon, Percent, Ppm, Usd, UsdPerOz, UsdPerTonne};

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

fn check_pos(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v <= 0.0 {
        return Err(domain_err(format!(
            "fmine-plan::refractory: {field} ({v}) must be finite and strictly positive"
        )));
    }
    Ok(())
}

fn check_nonneg(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v < 0.0 {
        return Err(domain_err(format!(
            "fmine-plan::refractory: {field} ({v}) must be finite and non-negative"
        )));
    }
    Ok(())
}

/// Four Corners roaster inputs (`Table 13-16`, `E661`): grade in `opt` and arsenic in `ppm`.
#[derive(Debug, Clone, PartialEq)]
pub struct FourCornersInput {
    pub block_id: String,
    pub grade_opt: Qty<OuncesPerShortTon>,
    pub arsenic_ppm: Qty<Ppm>,
}

/// Exact Four Corners affine tail & recovered grade (`Table 13-16`, `E661`).
#[derive(Debug, Clone, PartialEq)]
pub struct FourCornersRecoveryReport {
    pub block_id: String,
    pub tail_grade_opt: Qty<OuncesPerShortTon>,
    /// Affine recovered grade `0.873 * g - 1.821e-5 * As + 4.890e-4` (opt), ready for direct LP entry.
    pub recovered_grade_opt: Qty<OuncesPerShortTon>,
    pub recovered_grade_gpt: Qty<GramsPerTonne>,
    pub recovery_fraction: Qty<Fraction>,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Evaluate Four Corners roaster affine recovery (`Table 13-16`, `E661`):
/// `T = 1.821e-5 * As + 0.127 * g - 4.890e-4` (opt).
pub fn evaluate_four_corners_roaster(
    input: &FourCornersInput,
) -> Result<FourCornersRecoveryReport, Refusal> {
    if input.block_id.trim().is_empty() {
        return Err(domain_err(
            "fmine-plan::refractory: block_id must be non-empty",
        ));
    }
    let grade_opt = input.grade_opt.value();
    let arsenic_ppm = input.arsenic_ppm.value();
    check_pos(grade_opt, "grade_opt")?;
    check_nonneg(arsenic_ppm, "arsenic_ppm")?;

    let tail_grade_opt = 1.821e-5 * arsenic_ppm + 0.127 * grade_opt - 4.890e-4;
    let recovered_grade_opt = 0.873 * grade_opt - 1.821e-5 * arsenic_ppm + 4.890e-4;
    if tail_grade_opt < 0.0 || recovered_grade_opt < 0.0 || recovered_grade_opt > grade_opt {
        return Err(domain_err(format!(
            "fmine-plan::refractory: Four Corners (g={grade_opt} opt, As={arsenic_ppm} ppm) lies outside fitted affine domain (T={tail_grade_opt:.6})",
        )));
    }
    let recovery_fraction = recovered_grade_opt / grade_opt;

    Ok(FourCornersRecoveryReport {
        block_id: input.block_id.clone(),
        tail_grade_opt: Qty::new(tail_grade_opt),
        recovered_grade_opt: Qty::new(recovered_grade_opt),
        recovered_grade_gpt: Qty::new(recovered_grade_opt * GPT_PER_OPT),
        recovery_fraction: Qty::new(recovery_fraction),
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Second-order Jensen curvature correction input for Goldstrike roaster (`Table 13-12`, `E660`).
///
/// Curve: `R(g) = (a_pct - b_pct * exp(-k_per_opt * g)) / 100` (`g` in opt).
/// Defaults for Table 13-12: `a_pct = 92.03`, `b_pct = 37.36`, `k_per_opt = 12.94`.
#[derive(Debug, Clone, PartialEq)]
pub struct CurvatureCorrectionInput {
    pub domain_id: String,
    pub mean_grade_opt: Qty<OuncesPerShortTon>,
    pub grade_std_opt: Qty<OuncesPerShortTon>,
    pub a_pct: Qty<Percent>,
    pub b_pct: Qty<Percent>,
    pub k_per_opt: Qty<Neutral>,
}

/// Grade moments `(mean, std)` in troy ounces per short ton (`opt`) for curvature evaluation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradeMomentsOpt {
    pub mean_grade_opt: Qty<OuncesPerShortTon>,
    pub grade_std_opt: Qty<OuncesPerShortTon>,
}

impl CurvatureCorrectionInput {
    /// Canonical Goldstrike roaster curve (`Table 13-12`, `E660`).
    #[must_use]
    pub fn goldstrike_roaster(domain_id: impl Into<String>, moments: GradeMomentsOpt) -> Self {
        Self {
            domain_id: domain_id.into(),
            mean_grade_opt: moments.mean_grade_opt,
            grade_std_opt: moments.grade_std_opt,
            a_pct: Qty::new(92.03),
            b_pct: Qty::new(37.36),
            k_per_opt: Qty::new(12.94),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CurvatureCorrectionReport {
    pub domain_id: String,
    pub mean_grade_gpt: Qty<GramsPerTonne>,
    pub inflection_grade_opt: Qty<OuncesPerShortTon>,
    pub inflection_grade_gpt: Qty<GramsPerTonne>,
    /// Naive recovered grade `f(g_hat) = g_hat * R(g_hat)` (opt).
    pub plug_in_recovered_opt: Qty<OuncesPerShortTon>,
    /// Exact second derivative `f''(g_hat)` (`> 0` convex below ~5.30 g/t, `< 0` concave above).
    pub second_derivative_f2: Qty<Neutral>,
    /// Second-order Jensen correction `0.5 * f''(g_hat) * sigma_g^2` (opt).
    pub jensen_correction_opt: Qty<OuncesPerShortTon>,
    pub corrected_expected_recovered_opt: Qty<OuncesPerShortTon>,
    /// True when `f'' > 0` (plug-in block average UNDERSTATES expected recovered metal).
    pub plug_in_understates_recovery: bool,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Evaluate exact 2nd-order Jensen curvature correction for `f(g) = g * R(g)` (`Table 13-12`, `E660`).
pub fn evaluate_roaster_curvature_correction(
    input: &CurvatureCorrectionInput,
) -> Result<CurvatureCorrectionReport, Refusal> {
    if input.domain_id.trim().is_empty() {
        return Err(domain_err(
            "fmine-plan::refractory: domain_id must be non-empty",
        ));
    }
    let g = input.mean_grade_opt.value();
    let grade_std_opt = input.grade_std_opt.value();
    let a_pct = input.a_pct.value();
    let b_pct = input.b_pct.value();
    let k = input.k_per_opt.value();
    check_pos(g, "mean_grade_opt")?;
    check_nonneg(grade_std_opt, "grade_std_opt")?;
    check_pos(a_pct, "a_pct")?;
    check_nonneg(b_pct, "b_pct")?;
    check_pos(k, "k_per_opt")?;

    let a = a_pct / 100.0;
    let b = b_pct / 100.0;

    let e_kg = exp(-k * g);
    let r_hat = a - b * e_kg;
    if !(0.0..=1.0).contains(&r_hat) {
        return Err(domain_err(format!(
            "fmine-plan::refractory: R(g_hat) = {r_hat:.6} outside [0, 1]"
        )));
    }
    let plug_in_recovered_opt = g * r_hat;
    // f(g) = g*(a - b*e^(-k*g)) => f'(g) = a + b*(k*g - 1)*e^(-k*g) => f''(g) = b*k*e^(-k*g)*(2 - k*g)
    let second_derivative_f2 = b * k * e_kg * (2.0 - k * g);
    let jensen_correction_opt = 0.5 * second_derivative_f2 * grade_std_opt * grade_std_opt;
    let corrected_expected_recovered_opt = plug_in_recovered_opt + jensen_correction_opt;
    let inflection_grade_opt = 2.0 / k;

    Ok(CurvatureCorrectionReport {
        domain_id: input.domain_id.clone(),
        mean_grade_gpt: Qty::new(g * GPT_PER_OPT),
        inflection_grade_opt: Qty::new(inflection_grade_opt),
        inflection_grade_gpt: Qty::new(inflection_grade_opt * GPT_PER_OPT),
        plug_in_recovered_opt: Qty::new(plug_in_recovered_opt),
        second_derivative_f2: Qty::new(second_derivative_f2),
        jensen_correction_opt: Qty::new(jensen_correction_opt),
        corrected_expected_recovered_opt: Qty::new(corrected_expected_recovered_opt),
        plug_in_understates_recovery: second_derivative_f2 > 0.0,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Goldstrike autoclave operating campaign mode (`Tables 13-9, 13-10, 13-13, 13-14`, `E659`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoclaveMode {
    /// Alkaline mode: requires `CO3 > 8%` (Table 13-9).
    Alkaline,
    /// Acidic mode: requires `SS < 2.8%` and `CO3 < 8%` (Table 13-10), `+8.09` pp recovery uplift.
    Acidic,
}

/// Period feed summary for Goldstrike autoclave campaign optimization.
#[derive(Debug, Clone, PartialEq)]
pub struct AutoclavePeriodFeed {
    pub period_id: String,
    pub tonnes: Qty<Mass, Dry>,
    pub grade_opt: Qty<OuncesPerShortTon>,
    pub sulfide_sulfur_pct: Qty<Percent>,
    pub co3_pct: Qty<Percent>,
    /// Base alkaline recovery fraction (e.g. `0.78`). Acidic adds `acidic_recovery_uplift` (`0.0809`).
    pub alkaline_recovery_fraction: Qty<Fraction>,
    pub alkaline_cost_usd_per_t: Qty<UsdPerTonne>,
    pub acidic_cost_usd_per_t: Qty<UsdPerTonne>,
    /// If true, feed can be acidulated/blended to satisfy either mode; if false, strict chemistry gate applies.
    pub flexible_feed_chemistry: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AutoclaveCampaignInput {
    pub circuit_id: String,
    pub initial_mode: AutoclaveMode,
    pub metal_price_usd_per_oz: Qty<UsdPerOz>,
    /// Acidic over alkaline recovery uplift (`0.0809` per Tables 13-13/13-14, `E659`).
    pub acidic_recovery_uplift: Qty<Fraction>,
    /// Mode switch changeover cost `c_switch` (USD per switch `|y_t - y_{t-1}|`).
    pub mode_switch_cost_usd: Qty<Usd>,
    pub periods: Vec<AutoclavePeriodFeed>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AutoclavePeriodDecision {
    pub period_id: String,
    pub mode: AutoclaveMode,
    pub switched_from_prior: bool,
    pub recovery_fraction: Qty<Fraction>,
    pub period_net_margin_usd: Qty<Usd>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AutoclaveCampaignPlanReport {
    pub circuit_id: String,
    pub total_net_margin_usd: Qty<Usd>,
    pub total_switch_cost_usd: Qty<Usd>,
    pub switch_count: usize,
    pub decisions: Vec<AutoclavePeriodDecision>,
    pub digest_hex: String,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

fn mode_feasible(feed: &AutoclavePeriodFeed, mode: AutoclaveMode) -> bool {
    if feed.flexible_feed_chemistry {
        return true;
    }
    match mode {
        AutoclaveMode::Alkaline => feed.co3_pct.value() > 8.0,
        AutoclaveMode::Acidic => {
            feed.sulfide_sulfur_pct.value() < 2.8 && feed.co3_pct.value() < 8.0
        }
    }
}

fn period_margin_usd(
    feed: &AutoclavePeriodFeed,
    mode: AutoclaveMode,
    price_usd_per_oz: f64,
    acidic_uplift: f64,
) -> (f64, f64) {
    let rec = match mode {
        AutoclaveMode::Alkaline => feed.alkaline_recovery_fraction.value(),
        AutoclaveMode::Acidic => feed.alkaline_recovery_fraction.value() + acidic_uplift,
    };
    let cost_per_t = match mode {
        AutoclaveMode::Alkaline => feed.alkaline_cost_usd_per_t.value(),
        AutoclaveMode::Acidic => feed.acidic_cost_usd_per_t.value(),
    };
    // grade_opt is troy oz per short ton; convert metric tonnes -> short tons? Wait:
    // Use exact `grade_opt * (1 / 0.90718474)` = `grade_opt * GPT_PER_OPT / GRAMS_PER_TROY_OZ` oz/metric-tonne.
    let oz_per_metric_tonne =
        feed.grade_opt.value() * (GPT_PER_OPT / crate::cutoff::GRAMS_PER_TROY_OZ);
    let tonnes = feed.tonnes.value();
    let rev = tonnes * oz_per_metric_tonne * rec * price_usd_per_oz;
    let cost = tonnes * cost_per_t;
    (rec, rev - cost)
}

/// Globally optimal 2-state dynamic program for Goldstrike autoclave Alkaline/Acidic campaign modes.
pub fn optimize_autoclave_campaign_modes(
    input: &AutoclaveCampaignInput,
) -> Result<AutoclaveCampaignPlanReport, Refusal> {
    if input.circuit_id.trim().is_empty() || input.periods.is_empty() {
        return Err(domain_err(
            "fmine-plan::refractory: circuit_id and periods must be non-empty",
        ));
    }
    let metal_price_usd_per_oz = input.metal_price_usd_per_oz.value();
    let acidic_recovery_uplift = input.acidic_recovery_uplift.value();
    let mode_switch_cost_usd = input.mode_switch_cost_usd.value();
    check_pos(metal_price_usd_per_oz, "metal_price_usd_per_oz")?;
    check_nonneg(acidic_recovery_uplift, "acidic_recovery_uplift")?;
    check_nonneg(mode_switch_cost_usd, "mode_switch_cost_usd")?;

    let modes = [AutoclaveMode::Alkaline, AutoclaveMode::Acidic];
    let n = input.periods.len();
    for p in &input.periods {
        check_pos(p.tonnes.value(), "period.tonnes")?;
        check_nonneg(p.grade_opt.value(), "period.grade_opt")?;
        check_nonneg(p.sulfide_sulfur_pct.value(), "period.sulfide_sulfur_pct")?;
        check_nonneg(p.co3_pct.value(), "period.co3_pct")?;
        let alk_rec = p.alkaline_recovery_fraction.value();
        if !alk_rec.is_finite() || !(0.0..=1.0).contains(&alk_rec) {
            return Err(domain_err(
                "fmine-plan::refractory: alkaline_recovery_fraction must lie in [0, 1]",
            ));
        }
        if mode_feasible(p, AutoclaveMode::Acidic) && alk_rec + acidic_recovery_uplift > 1.0 {
            return Err(domain_err(format!(
                "fmine-plan::refractory: period '{}' acidic recovery ({:.4}) exceeds 1.0",
                p.period_id,
                alk_rec + acidic_recovery_uplift
            )));
        }
        check_nonneg(
            p.alkaline_cost_usd_per_t.value(),
            "period.alkaline_cost_usd_per_t",
        )?;
        check_nonneg(
            p.acidic_cost_usd_per_t.value(),
            "period.acidic_cost_usd_per_t",
        )?;
    }

    let init_idx = match input.initial_mode {
        AutoclaveMode::Alkaline => 0usize,
        AutoclaveMode::Acidic => 1usize,
    };

    let mut dp = vec![[f64::NEG_INFINITY; 2]; n];
    let mut prev = vec![[0usize; 2]; n];

    for t in 0..n {
        let feed = &input.periods[t];
        let mut any_feasible = false;
        for (m_idx, &mode) in modes.iter().enumerate() {
            if !mode_feasible(feed, mode) {
                continue;
            }
            let (_, margin) =
                period_margin_usd(feed, mode, metal_price_usd_per_oz, acidic_recovery_uplift);
            if t == 0 {
                let sw = if m_idx == init_idx {
                    0.0
                } else {
                    mode_switch_cost_usd
                };
                dp[0][m_idx] = margin - sw;
                prev[0][m_idx] = init_idx;
                any_feasible = true;
            } else {
                let mut best_val = f64::NEG_INFINITY;
                let mut best_p = 0usize;
                for (p_idx, &prev_dp) in dp[t - 1].iter().enumerate() {
                    if !prev_dp.is_finite() {
                        continue;
                    }
                    let sw = if p_idx == m_idx {
                        0.0
                    } else {
                        mode_switch_cost_usd
                    };
                    let cand = prev_dp + margin - sw;
                    if cand > best_val {
                        best_val = cand;
                        best_p = p_idx;
                    }
                }
                if best_val.is_finite() {
                    dp[t][m_idx] = best_val;
                    prev[t][m_idx] = best_p;
                    any_feasible = true;
                }
            }
        }
        if !any_feasible {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!(
                    "fmine-plan::refractory: autoclave feed '{}' satisfies neither Alkaline (CO3>8%) nor Acidic (SS<2.8%, CO3<8%)",
                    feed.period_id
                ),
            ));
        }
    }

    let mut cur = if dp[n - 1][1] > dp[n - 1][0] { 1 } else { 0 };
    let total_net_margin_usd = dp[n - 1][cur];
    let mut chosen_idx = vec![0usize; n];
    for t in (0..n).rev() {
        chosen_idx[t] = cur;
        cur = prev[t][cur];
    }

    let mut decisions = Vec::with_capacity(n);
    let mut switch_count = 0usize;
    let mut prior = init_idx;
    for (t, &m_idx) in chosen_idx.iter().enumerate() {
        let mode = modes[m_idx];
        let switched = m_idx != prior;
        if switched {
            switch_count += 1;
        }
        let (rec, margin) = period_margin_usd(
            &input.periods[t],
            mode,
            metal_price_usd_per_oz,
            acidic_recovery_uplift,
        );
        decisions.push(AutoclavePeriodDecision {
            period_id: input.periods[t].period_id.clone(),
            mode,
            switched_from_prior: switched,
            recovery_fraction: Qty::new(rec),
            period_net_margin_usd: Qty::new(margin),
        });
        prior = m_idx;
    }
    let total_switch_cost_usd = (switch_count as f64) * mode_switch_cost_usd;

    let mut enc = Encoder::new_frame(*b"POXC", 1);
    enc.put_str(&input.circuit_id);
    enc.put_u64(total_net_margin_usd.to_bits());
    enc.put_u64(switch_count as u64);
    for d in &decisions {
        enc.put_str(&d.period_id);
        enc.put_u8(match d.mode {
            AutoclaveMode::Alkaline => 0,
            AutoclaveMode::Acidic => 1,
        });
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(AutoclaveCampaignPlanReport {
        circuit_id: input.circuit_id.clone(),
        total_net_margin_usd: Qty::new(total_net_margin_usd),
        total_switch_cost_usd: Qty::new(total_switch_cost_usd),
        switch_count,
        decisions,
        digest_hex,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}
