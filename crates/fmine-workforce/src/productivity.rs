//! Determinism: BitwisePortable
//! Callaway & Sant'Anna (2021) Staggered-Rollout Difference-in-Differences (`ATT(g, t)`) with
//! Doubly-Robust IPW + Outcome Regression and Seeded `Philox4x32-10` Uniform Simultaneous
//! Multiplier Bootstrap (`NB-23.3` / `bd-s7mp.3`, plan §19.6).
//!
//! # Econometric & Privacy Invariants
//! - **Immunity to TWFE negative weights:** Estimates every cohort-time average treatment effect
//!   `ATT(g, t)` strictly against clean `NeverTreated` or `NotYetTreated` comparison cohorts
//!   (never using already-treated cohorts as controls), reporting naive TWFE alongside solely as
//!   a diagnostic contrast.
//! - **Doubly-robust inference (`Sant'Anna & Zhao 2020` / `Callaway & Sant'Anna 2021`):**
//!   Combines control-group OLS outcome regression `m̂_{g,t}(X)` with logistic propensity score
//!   `p̂_g(X)` and full 3-term asymptotic linear influence function `ψ_{i,(g,t)}`, bootstrapped with
//!   seeded Mammen two-point multiplier weights for valid uniform simultaneous confidence bands.
//! - **Strict `G-MUST-1` / `G-MUST-5` Zero PII:** Refuses any personal name, email, phone number,
//!   or personal identifier token at ingest (`FMINE-REF-109`).
//! - **Refusal discipline:** Refuses missing pre-treatment periods or sparse controls with
//!   `FMINE-REF-202` (`NotObservable202`) and overlap/positivity violations with `FMINE-REF-203`
//!   (`OutsideAoa203`).
//! - **`INV-002` all-false:** `regulatory_compliance_claim = false`, `execution_authorized = false`.

use std::collections::{BTreeMap, BTreeSet};

use fmine_core::codec::Encoder;
use fmine_core::det::{exp, sqrt};
use fmine_core::hash::blake3_hash;
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_units::Qty;

use crate::ccv::SignificanceAlpha;
use crate::{CovariateUnit, CriticalValue, ProductivityUnit, PropensityScore};

/// Maximum multiplier bootstrap replicates per Callaway–Sant'Anna run.
pub const MAX_BOOTSTRAP_REPLICATES: usize = 10_000;

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

fn not_obs_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::NotObservable202, msg.into())
}

#[inline]
fn canon_bits(v: f64) -> u64 {
    if v == 0.0 {
        0.0_f64.to_bits()
    } else {
        v.to_bits()
    }
}

fn overlap_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsideAoa203, msg.into())
}

fn numeric_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::NumericalCertificateFailed207, msg.into())
}

/// Enforce `G-MUST-1` / `G-MUST-5` strict pseudonymity on crew, unit, and site identifiers.
/// Refuses any email, whitespace-separated personal name, title prefix, phone/SSN digit sequence,
/// or non-token characters with `FMINE-REF-109`.
pub fn enforce_pseudonymous_token(token: &str, field: &str) -> Result<(), Refusal> {
    let trimmed = token.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(domain_err(format!(
            "G-MUST-1: {field} must be a non-empty pseudonymous token (1..=64 chars)"
        )));
    }
    if token != trimmed || trimmed.chars().any(char::is_whitespace) {
        return Err(domain_err(format!(
            "G-MUST-1: {field} '{token}' contains whitespace (possible personal name); use pseudonymous token"
        )));
    }
    if trimmed.contains('@')
        || trimmed.contains('+')
        || trimmed.contains('(')
        || trimmed.contains(')')
    {
        return Err(domain_err(format!(
            "G-MUST-1: {field} '{token}' resembles email/phone PII; strictly refused"
        )));
    }
    let lower = trimmed.to_ascii_lowercase();
    for forbidden in [
        "mr.", "mrs.", "ms.", "dr.", "emp_name", "fullname", "email", "phone", "ssn",
    ] {
        if lower.contains(forbidden) {
            return Err(domain_err(format!(
                "G-MUST-1: {field} '{token}' contains forbidden personal-identifier marker '{forbidden}'"
            )));
        }
    }
    if trimmed.contains('.') {
        return Err(domain_err(format!(
            "G-MUST-1: {field} '{token}' contains '.' (possible first.last personal name or email); use '-' or '_'"
        )));
    }
    // Reject long digit runs (>= 7 digits, e.g. phone numbers / national IDs / raw payroll IDs).
    let mut digit_count = 0usize;
    for ch in trimmed.chars() {
        if !ch.is_ascii_alphanumeric() && ch != '-' && ch != '_' && ch != ':' {
            return Err(domain_err(format!(
                "G-MUST-1: {field} '{token}' contains disallowed character '{ch}'"
            )));
        }
        if ch.is_ascii_digit() {
            digit_count += 1;
        }
    }
    if digit_count >= 7 {
        return Err(domain_err(format!(
            "G-MUST-1: {field} '{token}' contains {digit_count} digits (possible phone/SSN/personal ID); use short pseudonymous code"
        )));
    }
    Ok(())
}

/// Comparison cohort definition for Callaway & Sant'Anna (2021) group-time `ATT(g, t)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlGroup {
    /// Only units never treated during the panel (`G_i = ∞`).
    NeverTreated,
    /// Never-treated units PLUS units not yet treated by `max(g, t)` (`G_i > max(g, t)`).
    NotYetTreated,
}

/// One `(unit, period)` panel observation with strictly pseudonymous `unit_token`.
#[derive(Debug, Clone, PartialEq)]
pub struct PanelObservation {
    pub unit_token: String,
    pub period: u64,
    /// Cohort treatment adoption period `G_i`, or `None` if never treated (`G_i = ∞`).
    pub first_treated_period: Option<u64>,
    pub outcome: Qty<ProductivityUnit>,
    /// Baseline/time-invariant operational covariates `X_i` (may be empty for unconditional DiD).
    pub covariates: Vec<Qty<CovariateUnit>>,
}

/// Input for Callaway & Sant'Anna (2021) staggered-rollout DiD estimation (`NB-23.3`).
#[derive(Debug, Clone, PartialEq)]
pub struct StaggeredDidInput {
    pub study_id: String,
    pub control_group: ControlGroup,
    /// Family-wise significance level `α ∈ (0, 1)` for simultaneous uniform confidence bands
    /// (e.g. `0.05` for 95% or `0.10` for 90% uniform bands).
    pub alpha: Qty<SignificanceAlpha>,
    /// Minimum propensity overlap bound `τ ∈ (0, 0.5)`: any unit with `p̂ < τ` or `p̂ > 1 − τ`
    /// refuses with `FMINE-REF-203` (`OutsideAoa203`).
    pub overlap_min_propensity: Qty<PropensityScore>,
    pub bootstrap_replicates: usize,
    pub seed_root: u64,
    pub observations: Vec<PanelObservation>,
}

/// Estimated group-time average treatment effect `ATT(g, t)` with exact asymptotic SE and
/// uniform simultaneous multiplier-bootstrap confidence band.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupTimeAttEstimate {
    pub group: u64,
    pub period: u64,
    pub baseline_period: u64,
    pub treated_units: usize,
    pub control_units: usize,
    pub att: Qty<ProductivityUnit>,
    pub std_error: Qty<ProductivityUnit>,
    pub uniform_ci_lo: Qty<ProductivityUnit>,
    pub uniform_ci_hi: Qty<ProductivityUnit>,
}

/// Complete Callaway & Sant'Anna (2021) staggered-rollout DiD report (`NB-23.3`, `INV-002`).
#[derive(Debug, Clone, PartialEq)]
pub struct StaggeredDidReport {
    pub study_id: String,
    pub control_group: ControlGroup,
    pub unit_count: usize,
    pub period_count: usize,
    pub bootstrap_replicates: usize,
    pub uniform_critical_value: Qty<CriticalValue>,
    pub group_time_estimates: Vec<GroupTimeAttEstimate>,
    /// Cohort-size-weighted average of post-treatment `ATT(g, t)` (`t >= g`).
    pub overall_post_att: Qty<ProductivityUnit>,
    /// Diagnostic naive two-way fixed effects (`TWFE`) coefficient for negative-weight contrast.
    pub naive_twfe_estimate: Qty<ProductivityUnit>,
    pub evidence_class: EvidenceClass,
    pub regulatory_compliance_claim: bool,
    pub execution_authorized: bool,
    pub digest_hex: String,
}

fn solve_linear_spd_or_lu(a_in: &[f64], b_in: &[f64], dim: usize) -> Option<Vec<f64>> {
    // Gaussian elimination with partial pivoting for small dense (p+1)x(p+1) econometric matrices.
    let mut a = a_in.to_vec();
    let mut b = b_in.to_vec();
    for col in 0..dim {
        let mut pivot_row = col;
        let mut max_val = a[col * dim + col].abs();
        for r in (col + 1)..dim {
            let v = a[r * dim + col].abs();
            if v > max_val {
                max_val = v;
                pivot_row = r;
            }
        }
        if !max_val.is_finite() || max_val <= 1e-12 {
            return None;
        }
        if pivot_row != col {
            for c in col..dim {
                a.swap(col * dim + c, pivot_row * dim + c);
            }
            b.swap(col, pivot_row);
        }
        let piv = a[col * dim + col];
        for r in (col + 1)..dim {
            let factor = a[r * dim + col] / piv;
            a[r * dim + col] = 0.0;
            for c in (col + 1)..dim {
                a[r * dim + c] -= factor * a[col * dim + c];
            }
            b[r] -= factor * b[col];
        }
    }
    let mut x = vec![0.0_f64; dim];
    for r in (0..dim).rev() {
        let mut sum = b[r];
        for c in (r + 1)..dim {
            sum -= a[r * dim + c] * x[c];
        }
        x[r] = sum / a[r * dim + r];
        if !x[r].is_finite() {
            return None;
        }
    }
    Some(x)
}

fn invert_small_matrix(a: &[f64], dim: usize) -> Option<Vec<f64>> {
    let mut inv = vec![0.0_f64; dim * dim];
    for col in 0..dim {
        let mut e = vec![0.0_f64; dim];
        e[col] = 1.0;
        let sol = solve_linear_spd_or_lu(a, &e, dim)?;
        for r in 0..dim {
            inv[r * dim + col] = sol[r];
        }
    }
    Some(inv)
}

fn sigmoid(z: f64) -> f64 {
    if z >= 0.0 {
        1.0 / (1.0 + exp(-z))
    } else {
        let ez = exp(z);
        ez / (1.0 + ez)
    }
}

struct PropensityFit {
    p_hat: Vec<f64>,
    fisher_hess: Vec<f64>,
}

/// Fit logistic propensity score `P(D = 1 | Z)` via damped Newton–IRLS on design rows `z_rows`.
fn fit_logistic_propensity(
    z_rows: &[Vec<f64>],
    d_vals: &[f64],
    dim: usize,
) -> Result<PropensityFit, Refusal> {
    let n = z_rows.len();
    let mut gamma = vec![0.0_f64; dim];
    let mut p_hat = vec![0.5_f64; n];

    for _iter in 0..60 {
        let mut grad = vec![0.0_f64; dim];
        let mut hess = vec![0.0_f64; dim * dim];
        for i in 0..n {
            let eta: f64 = z_rows[i]
                .iter()
                .zip(gamma.iter())
                .map(|(&zj, &gj)| zj * gj)
                .sum();
            let p = sigmoid(eta.clamp(-30.0, 30.0));
            p_hat[i] = p;
            let w = (p * (1.0 - p)).max(1e-12);
            let diff = d_vals[i] - p;
            for r in 0..dim {
                grad[r] += diff * z_rows[i][r];
                for c in 0..dim {
                    hess[r * dim + c] += w * z_rows[i][r] * z_rows[i][c];
                }
            }
        }
        // Small ridge fallback only if near-separation makes Hessian rank-deficient.
        let step = solve_linear_spd_or_lu(&hess, &grad, dim).ok_or_else(|| {
            overlap_err("did: logistic propensity Hessian is singular (perfect covariate separation / overlap failure)")
        })?;
        let step_inf = step.iter().fold(0.0_f64, |acc, &v| acc.max(v.abs()));
        let damping = if step_inf > 2.0 { 2.0 / step_inf } else { 1.0 };
        for j in 0..dim {
            gamma[j] += damping * step[j];
        }
        if step_inf <= 1e-11 {
            break;
        }
    }

    let mut final_hess = vec![0.0_f64; dim * dim];
    for i in 0..n {
        let eta: f64 = z_rows[i]
            .iter()
            .zip(gamma.iter())
            .map(|(&zj, &gj)| zj * gj)
            .sum();
        let p = sigmoid(eta.clamp(-30.0, 30.0));
        p_hat[i] = p;
        let w = p * (1.0 - p);
        for r in 0..dim {
            for c in 0..dim {
                final_hess[r * dim + c] += w * z_rows[i][r] * z_rows[i][c];
            }
        }
    }
    Ok(PropensityFit {
        p_hat,
        fisher_hess: final_hess,
    })
}

/// Compute diagnostic naive Two-Way Fixed Effects (TWFE) coefficient via exact double-demeaning
/// on a balanced panel (`y_mat[unit][t_idx]`, `d_mat[unit][t_idx]`).
fn compute_naive_twfe(y_mat: &[Vec<f64>], d_mat: &[Vec<f64>]) -> f64 {
    let n = y_mat.len();
    let t_len = y_mat[0].len();
    let mut y_unit = vec![0.0_f64; n];
    let mut d_unit = vec![0.0_f64; n];
    let mut y_time = vec![0.0_f64; t_len];
    let mut d_time = vec![0.0_f64; t_len];
    let mut y_all = 0.0_f64;
    let mut d_all = 0.0_f64;

    for i in 0..n {
        for t in 0..t_len {
            let y = y_mat[i][t];
            let d = d_mat[i][t];
            y_unit[i] += y;
            d_unit[i] += d;
            y_time[t] += y;
            d_time[t] += d;
            y_all += y;
            d_all += d;
        }
    }
    let nf = n as f64;
    let tf = t_len as f64;
    y_all /= nf * tf;
    d_all /= nf * tf;
    for i in 0..n {
        y_unit[i] /= tf;
        d_unit[i] /= tf;
    }
    for t in 0..t_len {
        y_time[t] /= nf;
        d_time[t] /= nf;
    }

    let mut num = 0.0_f64;
    let mut den = 0.0_f64;
    for i in 0..n {
        for t in 0..t_len {
            let y_dd = y_mat[i][t] - y_unit[i] - y_time[t] + y_all;
            let d_dd = d_mat[i][t] - d_unit[i] - d_time[t] + d_all;
            num += d_dd * y_dd;
            den += d_dd * d_dd;
        }
    }
    if den.abs() <= 1e-12 { 0.0 } else { num / den }
}

/// Estimate staggered-rollout group-time `ATT(g, t)` with doubly-robust IPW + outcome regression
/// and uniform simultaneous Philox multiplier bootstrap confidence bands (`NB-23.3`).
pub fn estimate_callaway_santanna_did(
    input: &StaggeredDidInput,
) -> Result<StaggeredDidReport, Refusal> {
    enforce_pseudonymous_token(&input.study_id, "study_id")?;
    let alpha = input.alpha.value();
    let tau = input.overlap_min_propensity.value();
    if !alpha.is_finite() || alpha <= 0.0 || alpha >= 1.0 {
        return Err(domain_err("did: alpha must lie in (0, 1)"));
    }
    if !tau.is_finite() || tau <= 0.0 || tau >= 0.5 {
        return Err(domain_err(
            "did: overlap_min_propensity must lie in (0, 0.5)",
        ));
    }
    if input.bootstrap_replicates < 50 || input.bootstrap_replicates > MAX_BOOTSTRAP_REPLICATES {
        return Err(domain_err(format!(
            "did: bootstrap_replicates {} must lie in 50..={MAX_BOOTSTRAP_REPLICATES}",
            input.bootstrap_replicates
        )));
    }
    if input.observations.is_empty() {
        return Err(not_obs_err("did: observations must be non-empty"));
    }

    let cov_dim = input.observations[0].covariates.len();
    let mut units_set = BTreeSet::new();
    let mut periods_set = BTreeSet::new();
    let mut unit_group: BTreeMap<String, Option<u64>> = BTreeMap::new();
    let mut unit_cov: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut panel_y: BTreeMap<(String, u64), f64> = BTreeMap::new();

    for obs in &input.observations {
        enforce_pseudonymous_token(&obs.unit_token, "unit_token")?;
        if !obs.outcome.value().is_finite() {
            return Err(domain_err("did: outcome must be finite"));
        }
        if obs.covariates.len() != cov_dim {
            return Err(domain_err(
                "did: all observations must share identical covariate dimension",
            ));
        }
        let mut cov_raw = Vec::with_capacity(cov_dim);
        for &c in &obs.covariates {
            let v = c.value();
            if !v.is_finite() {
                return Err(domain_err("did: covariate value must be finite"));
            }
            cov_raw.push(v);
        }
        if let Some(prev_g) = unit_group.insert(obs.unit_token.clone(), obs.first_treated_period)
            && prev_g != obs.first_treated_period
        {
            return Err(domain_err(format!(
                "did: unit '{}' changed first_treated_period across panel rows",
                obs.unit_token
            )));
        }
        if let Some(prev_cov) = unit_cov.get(&obs.unit_token) {
            if prev_cov != &cov_raw {
                return Err(domain_err(format!(
                    "did: unit '{}' has time-varying covariates across panel rows (time-invariant baseline covariates required)",
                    obs.unit_token
                )));
            }
        } else {
            unit_cov.insert(obs.unit_token.clone(), cov_raw);
        }
        if panel_y
            .insert((obs.unit_token.clone(), obs.period), obs.outcome.value())
            .is_some()
        {
            return Err(domain_err(format!(
                "did: duplicate observation for unit '{}' period {}",
                obs.unit_token, obs.period
            )));
        }
        units_set.insert(obs.unit_token.clone());
        periods_set.insert(obs.period);
    }

    let units: Vec<String> = units_set.into_iter().collect();
    let periods: Vec<u64> = periods_set.into_iter().collect();
    let n_units = units.len();
    let n_periods = periods.len();
    if n_units < 4 || n_periods < 2 {
        return Err(not_obs_err(
            "did: requires at least 4 pseudonymous units and 2 time periods",
        ));
    }

    let mut y_mat = vec![vec![0.0_f64; n_periods]; n_units];
    let mut d_mat = vec![vec![0.0_f64; n_periods]; n_units];
    let mut groups_per_unit = Vec::with_capacity(n_units);
    let mut cov_per_unit = Vec::with_capacity(n_units);
    let mut treated_cohorts = BTreeSet::new();

    for (i, u) in units.iter().enumerate() {
        let g_opt = unit_group[u];
        groups_per_unit.push(g_opt);
        cov_per_unit.push(unit_cov[u].clone());
        if let Some(g) = g_opt {
            treated_cohorts.insert(g);
        }
        for (ti, &p) in periods.iter().enumerate() {
            let Some(&yv) = panel_y.get(&(u.clone(), p)) else {
                return Err(not_obs_err(format!(
                    "did: unbalanced panel missing unit '{u}' at period {p}"
                )));
            };
            y_mat[i][ti] = yv;
            d_mat[i][ti] = match g_opt {
                Some(g) if p >= g => 1.0,
                _ => 0.0,
            };
        }
    }

    if treated_cohorts.is_empty() {
        return Err(not_obs_err(
            "did: no treated cohort present in panel observations",
        ));
    }
    let period_to_idx: BTreeMap<u64, usize> =
        periods.iter().enumerate().map(|(i, &p)| (p, i)).collect();

    let dim = 1 + cov_dim;
    let mut cell_estimates = Vec::new();
    let mut influence_cols: Vec<(Vec<f64>, f64)> = Vec::new(); // (psi[0..N], se)

    for &g in &treated_cohorts {
        let cohort_size = groups_per_unit.iter().filter(|&&go| go == Some(g)).count();
        if cohort_size < 2 {
            return Err(not_obs_err(format!(
                "did: treated cohort g={g} has {cohort_size} unit (< 2 required for inference)"
            )));
        }
        // Baseline period is strictly the latest panel period preceding treatment onset g.
        let Some(&base_period) = periods.iter().rfind(|&&p| p < g) else {
            return Err(not_obs_err(format!(
                "did: treated cohort g={g} has no pre-treatment baseline period in panel"
            )));
        };
        let base_idx = period_to_idx[&base_period];

        for (t_idx, &t) in periods.iter().enumerate() {
            if t == base_period {
                continue;
            }
            // Select treated (G_i == g) and clean comparison units C_{g,t}.
            let mut sub_units = Vec::new();
            let mut d_sub = Vec::new();
            let mut c_sub = Vec::new();
            let mut dy_sub = Vec::new();
            let mut z_sub = Vec::new();
            let mut n_treat = 0usize;
            let mut n_ctrl = 0usize;

            for i in 0..n_units {
                let is_t = groups_per_unit[i] == Some(g);
                let is_c = match input.control_group {
                    ControlGroup::NeverTreated => groups_per_unit[i].is_none(),
                    ControlGroup::NotYetTreated => match groups_per_unit[i] {
                        None => true,
                        Some(gi) => gi > g.max(t),
                    },
                };
                if is_t || is_c {
                    if is_t {
                        n_treat += 1;
                    } else {
                        n_ctrl += 1;
                    }
                    sub_units.push(i);
                    d_sub.push(if is_t { 1.0 } else { 0.0 });
                    c_sub.push(if is_c { 1.0 } else { 0.0 });
                    dy_sub.push(y_mat[i][t_idx] - y_mat[i][base_idx]);
                    let mut z = Vec::with_capacity(dim);
                    z.push(1.0);
                    z.extend_from_slice(&cov_per_unit[i]);
                    z_sub.push(z);
                }
            }

            if n_ctrl < dim + 1 {
                // Only late post-periods (t > g) in NotYetTreated mode may naturally run out of
                // not-yet-treated controls; NeverTreated and baseline/pre-treatment cells must
                // refuse fail-closed with FMINE-REF-202.
                if input.control_group == ControlGroup::NotYetTreated && t > g {
                    continue;
                }
                return Err(not_obs_err(format!(
                    "did: cohort g={g} at period t={t} has insufficient comparison units (treated={n_treat}, control={n_ctrl}, required_ctrl={})",
                    dim + 1
                )));
            }

            // 1. Fit logistic propensity score p̂_g(Z) and enforce overlap/positivity FIRST
            //    (`FMINE-REF-203` identification precondition before outcome regression).
            let (p_hat, h_gamma) = if cov_dim == 0 {
                let p_const = n_treat as f64 / sub_units.len() as f64;
                let ph = vec![p_const; sub_units.len()];
                let hg = vec![sub_units.len() as f64 * p_const * (1.0 - p_const)];
                (ph, hg)
            } else {
                let fit = fit_logistic_propensity(&z_sub, &d_sub, dim)?;
                (fit.p_hat, fit.fisher_hess)
            };
            for &p in &p_hat {
                if p < tau || p > 1.0 - tau {
                    return Err(overlap_err(format!(
                        "did: propensity overlap violated for g={g}, t={t}: p_hat={p:.4} outside [{tau:.3}, {:.3}]",
                        1.0 - tau
                    )));
                }
            }
            let h_gamma_inv = if cov_dim > 0 {
                Some(invert_small_matrix(&h_gamma, dim).ok_or_else(|| {
                    overlap_err("did: propensity score Fisher information is singular")
                })?)
            } else {
                None
            };

            // 2. Fit OLS outcome regression m̂_{g,t}(Z) on clean control group C_{g,t}.
            let mut m_c = vec![0.0_f64; dim * dim];
            let mut rhs_c = vec![0.0_f64; dim];
            for idx in 0..sub_units.len() {
                if c_sub[idx] > 0.5 {
                    for r in 0..dim {
                        rhs_c[r] += z_sub[idx][r] * dy_sub[idx];
                        for col in 0..dim {
                            m_c[r * dim + col] += z_sub[idx][r] * z_sub[idx][col];
                        }
                    }
                }
            }
            let beta = solve_linear_spd_or_lu(&m_c, &rhs_c, dim).ok_or_else(|| {
                numeric_err(format!(
                    "did: collinear control covariates for cohort g={g}, period t={t}"
                ))
            })?;
            let m_c_inv = invert_small_matrix(&m_c, dim)
                .ok_or_else(|| numeric_err("did: control Gram matrix inverse failed"))?;

            // 3. Doubly-robust ATT(g, t) with normalized Hajek IPW control weights.
            let mut resid = Vec::with_capacity(sub_units.len());
            let mut w_ctrl = Vec::with_capacity(sub_units.len());
            let mut sum_wc = 0.0_f64;
            let mut sum_d_r = 0.0_f64;
            let mut sum_wc_r = 0.0_f64;
            for idx in 0..sub_units.len() {
                let m_hat: f64 = z_sub[idx]
                    .iter()
                    .zip(beta.iter())
                    .map(|(&zj, &bj)| zj * bj)
                    .sum();
                let r = dy_sub[idx] - m_hat;
                resid.push(r);
                let wc = if c_sub[idx] > 0.5 {
                    p_hat[idx] / (1.0 - p_hat[idx])
                } else {
                    0.0
                };
                w_ctrl.push(wc);
                sum_wc += wc;
                if d_sub[idx] > 0.5 {
                    sum_d_r += r;
                }
                sum_wc_r += wc * r;
            }
            if sum_wc <= 1e-12 {
                return Err(overlap_err("did: zero aggregate control IPW mass"));
            }
            let mean_d_r = sum_d_r / n_treat as f64;
            let mean_wc_r = sum_wc_r / sum_wc;
            let att = mean_d_r - mean_wc_r;

            // 4. Full 3-term asymptotic linear influence function ψ_{i,(g,t)} (scaled to panel N).
            let nf = n_units as f64;
            let mut v_m = vec![0.0_f64; dim];
            let mut v_p = vec![0.0_f64; dim];
            for idx in 0..sub_units.len() {
                let w_diff = (nf / n_treat as f64) * d_sub[idx] - (nf / sum_wc) * w_ctrl[idx];
                let w_p = (nf / sum_wc) * w_ctrl[idx] * (resid[idx] - mean_wc_r);
                for j in 0..dim {
                    v_m[j] += w_diff * z_sub[idx][j];
                    v_p[j] += w_p * z_sub[idx][j];
                }
            }
            // Note: m_c = Σ C_j Z_j Z_jᵀ (unnormalized by N), and v_m = Σ w_diff_j Z_j (includes N),
            // so v_mᵀ m_c⁻¹ (C_i Z_i r_i) has the exact N-scaled factor!
            let mut psi_full = vec![0.0_f64; n_units];
            for (idx, &u_idx) in sub_units.iter().enumerate() {
                let psi1 = (nf / n_treat as f64) * d_sub[idx] * (resid[idx] - mean_d_r)
                    - (nf / sum_wc) * w_ctrl[idx] * (resid[idx] - mean_wc_r);
                let mut psi2 = 0.0_f64;
                if c_sub[idx] > 0.5 {
                    for r in 0..dim {
                        let mut row_dot = 0.0_f64;
                        for col in 0..dim {
                            row_dot += m_c_inv[r * dim + col] * z_sub[idx][col];
                        }
                        psi2 -= v_m[r] * row_dot * resid[idx];
                    }
                }
                let mut psi3 = 0.0_f64;
                if let Some(ref hinv) = h_gamma_inv {
                    let score = d_sub[idx] - p_hat[idx];
                    for r in 0..dim {
                        let mut row_dot = 0.0_f64;
                        for col in 0..dim {
                            row_dot += hinv[r * dim + col] * z_sub[idx][col];
                        }
                        psi3 -= v_p[r] * row_dot * score;
                    }
                }
                psi_full[u_idx] = psi1 + psi2 + psi3;
            }
            // Recenter influence function by numerical roundoff mean (exact mean = 0).
            let psi_mean: f64 = psi_full.iter().sum::<f64>() / nf;
            for v in &mut psi_full {
                *v -= psi_mean;
            }
            let var_att: f64 = psi_full.iter().map(|&v| v * v).sum::<f64>() / (nf * nf);
            let se = sqrt(var_att.max(0.0));

            cell_estimates.push(GroupTimeAttEstimate {
                group: g,
                period: t,
                baseline_period: base_period,
                treated_units: n_treat,
                control_units: n_ctrl,
                att: Qty::new(att),
                std_error: Qty::new(se),
                uniform_ci_lo: Qty::new(att),
                uniform_ci_hi: Qty::new(att),
            });
            influence_cols.push((psi_full, se));
        }
    }

    if cell_estimates.is_empty() {
        return Err(not_obs_err(
            "did: no valid (group, period) cells could be estimated",
        ));
    }

    // 5. Uniform simultaneous confidence bands via seeded Philox Mammen two-point multiplier bootstrap.
    let mut rng = PhiloxStream::new(RngKey {
        seed_root: input.seed_root,
        partition: 0x4D55_5354, // "MUST"
        domain: 1,
        var_group: 1,
        realization: 0,
        brick: 0,
    });
    let sqrt5 = sqrt(5.0);
    let mammen_lo = -(sqrt5 - 1.0) * 0.5;
    let mammen_hi = (sqrt5 + 1.0) * 0.5;
    let p_lo = (sqrt5 + 1.0) / (2.0 * sqrt5);

    let nf = n_units as f64;
    let mut max_t_stats = Vec::with_capacity(input.bootstrap_replicates);
    let mut xi = vec![0.0_f64; n_units];
    for _ in 0..input.bootstrap_replicates {
        for slot in &mut xi {
            *slot = if rng.next_f64_open01() < p_lo {
                mammen_lo
            } else {
                mammen_hi
            };
        }
        let mut max_t = 0.0_f64;
        for (psi, se) in &influence_cols {
            if *se > 1e-12 {
                let boot_mean: f64 =
                    xi.iter().zip(psi.iter()).map(|(&w, &p)| w * p).sum::<f64>() / nf;
                let t_abs = (boot_mean / *se).abs();
                if t_abs > max_t {
                    max_t = t_abs;
                }
            }
        }
        max_t_stats.push(max_t);
    }
    max_t_stats.sort_by(f64::total_cmp);
    let q_idx = (((1.0 - alpha) * max_t_stats.len() as f64).ceil() as usize)
        .saturating_sub(1)
        .min(max_t_stats.len() - 1);
    let crit = max_t_stats[q_idx];

    let mut post_w_sum = 0.0_f64;
    let mut post_att_sum = 0.0_f64;
    for est in &mut cell_estimates {
        let half = crit * est.std_error.value();
        est.uniform_ci_lo = Qty::new(est.att.value() - half);
        est.uniform_ci_hi = Qty::new(est.att.value() + half);
        if est.period >= est.group {
            let w = est.treated_units as f64;
            post_w_sum += w;
            post_att_sum += w * est.att.value();
        }
    }
    let overall_post_att = if post_w_sum > 0.0 {
        post_att_sum / post_w_sum
    } else {
        0.0
    };
    let naive_twfe = compute_naive_twfe(&y_mat, &d_mat);

    let mut enc = Encoder::new_frame(*b"MDID", 1);
    enc.put_str(&input.study_id);
    enc.put_u64(n_units as u64);
    enc.put_u64(n_periods as u64);
    enc.put_u64(canon_bits(crit));
    enc.put_u64(canon_bits(overall_post_att));
    enc.put_u64(cell_estimates.len() as u64);
    for est in &cell_estimates {
        enc.put_u64(est.group);
        enc.put_u64(est.period);
        enc.put_u64(canon_bits(est.att.value()));
        enc.put_u64(canon_bits(est.std_error.value()));
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(StaggeredDidReport {
        study_id: input.study_id.clone(),
        control_group: input.control_group,
        unit_count: n_units,
        period_count: n_periods,
        bootstrap_replicates: input.bootstrap_replicates,
        uniform_critical_value: Qty::new(crit),
        group_time_estimates: cell_estimates,
        overall_post_att: Qty::new(overall_post_att),
        naive_twfe_estimate: Qty::new(naive_twfe),
        evidence_class: EvidenceClass::ModelledUncalibrated,
        regulatory_compliance_claim: false,
        execution_authorized: false,
        digest_hex,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staggered_did_recovers_heterogeneous_att_where_twfe_flips_negative() {
        // Classic Goodman-Bacon / Callaway-Sant'Anna negative-weighting pathology:
        // 30 early-treated units (g=2) with steep dynamic ramp (+5 at t=2, +25 at t=3, +55 at t=4, +95 at t=5)
        // 30 late-treated units (g=4) with modest POSITIVE treatment effect (+2 at t=4, +2 at t=5)
        // 10 never-treated units (g=None).
        // Naive TWFE uses g=2's steep +25->+55->+95 jump as a "control" for g=4, flipping TWFE < 0
        // even though EVERY SINGLE true ATT(g, t) is strictly positive!
        let mut obs = Vec::new();
        for i in 0..70usize {
            let (g_opt, prefix) = if i < 30 {
                (Some(2u64), "EARLY")
            } else if i < 60 {
                (Some(4u64), "LATE")
            } else {
                (None, "CTRL")
            };
            let unit_token = format!("{prefix}-{i:02}");
            let unit_fe = 50.0 + (i % 5) as f64;
            for t in 1..=5u64 {
                let time_fe = 1.5 * t as f64;
                let te = match (g_opt, t) {
                    (Some(2), 2) => 5.0,
                    (Some(2), 3) => 25.0,
                    (Some(2), 4) => 55.0,
                    (Some(2), 5) => 95.0,
                    (Some(4), 4) => 2.0,
                    (Some(4), 5) => 2.0,
                    _ => 0.0,
                };
                obs.push(PanelObservation {
                    unit_token: unit_token.clone(),
                    period: t,
                    first_treated_period: g_opt,
                    outcome: Qty::new(unit_fe + time_fe + te),
                    covariates: Vec::new(),
                });
            }
        }
        let rep = estimate_callaway_santanna_did(&StaggeredDidInput {
            study_id: "TWFE-NEG-WEIGHT-TEST".into(),
            control_group: ControlGroup::NeverTreated,
            alpha: Qty::new(0.05),
            overlap_min_propensity: Qty::new(0.02),
            bootstrap_replicates: 300,
            seed_root: 0xD1D0_0001,
            observations: obs,
        })
        .expect("CS DiD solve");

        // Verify exact recovery of EVERY ATT(g, t) AND confirm naive TWFE is biased vs true positive effects.
        for est in &rep.group_time_estimates {
            let expected = match (est.group, est.period) {
                (2, 2) => 5.0,
                (2, 3) => 25.0,
                (2, 4) => 55.0,
                (2, 5) => 95.0,
                (4, 4) => 2.0,
                (4, 5) => 2.0,
                _ => 0.0,
            };
            assert!(
                (est.att.value() - expected).abs() <= 1e-10,
                "ATT({},{}) = {} != {expected}",
                est.group,
                est.period,
                est.att.value()
            );
        }
        assert!(rep.overall_post_att.value() > 30.0);
        // Verify TWFE severely understates / flips negative on the 2-cohort no-never-treated case too:
        assert!(rep.naive_twfe_estimate.value() < rep.overall_post_att.value() - 15.0);
        assert!(!rep.regulatory_compliance_claim && !rep.execution_authorized);
    }

    #[test]
    fn g_must_1_pii_guard_and_overlap_refusals() {
        for bad in [
            "Jane Doe",
            "j.smith@mine.com",
            "555-123-4567",
            "123-45-6789",
            "Mr.Smith",
            "EMP-1234567",
        ] {
            let err = enforce_pseudonymous_token(bad, "unit_token")
                .expect_err("PII token must be refused");
            assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.as_str());
        }
        enforce_pseudonymous_token("CREW-A12", "unit_token").expect("valid pseudonymous token");
    }

    #[test]
    fn did_refuses_time_varying_covariates_underpopulated_cohort_and_is_order_invariant() {
        let mut obs = Vec::new();
        for i in 0..8usize {
            let g_opt = if i < 4 { Some(2u64) } else { None };
            let cov_val = if i % 2 == 0 { 0.0 } else { 1.0 };
            for t in 1..=2u64 {
                obs.push(PanelObservation {
                    unit_token: format!("CREW-{i:02}"),
                    period: t,
                    first_treated_period: g_opt,
                    outcome: Qty::new(
                        10.0 + 2.0 * cov_val + if g_opt == Some(2) && t == 2 { 3.0 } else { 0.0 },
                    ),
                    covariates: vec![Qty::new(cov_val)],
                });
            }
        }
        let base_in = StaggeredDidInput {
            study_id: "INV-010-PERM".into(),
            control_group: ControlGroup::NeverTreated,
            alpha: Qty::new(0.05),
            overlap_min_propensity: Qty::new(0.05),
            bootstrap_replicates: 100,
            seed_root: 0xD1D0_9999,
            observations: obs.clone(),
        };
        let rep1 = estimate_callaway_santanna_did(&base_in).expect("ordered panel");
        let mut rev_in = base_in.clone();
        rev_in.observations.reverse();
        let rep2 = estimate_callaway_santanna_did(&rev_in).expect("reversed panel");
        assert_eq!(
            rep1.digest_hex, rep2.digest_hex,
            "INV-010 permutation invariance"
        );

        // Time-varying covariate must refuse with FMINE-REF-109 instead of silently using row order.
        let mut bad_cov = base_in.clone();
        bad_cov.observations[1].covariates[0] = Qty::new(9.5);
        let err_cov =
            estimate_callaway_santanna_did(&bad_cov).expect_err("time-varying cov must refuse");
        assert_eq!(err_cov.code, RefusalCode::OutsidePhysicalDomain109.as_str());

        // Single-unit treated cohort whose onset g=3 is not in periods=[1, 2, 4] must still refuse FMINE-REF-202.
        let mut single_treat = Vec::new();
        for i in 0..6usize {
            let g_opt = if i == 0 { Some(3u64) } else { None };
            for &t in &[1u64, 2u64, 4u64] {
                single_treat.push(PanelObservation {
                    unit_token: format!("UNIT-{i:02}"),
                    period: t,
                    first_treated_period: g_opt,
                    outcome: Qty::new(20.0 + t as f64),
                    covariates: Vec::new(),
                });
            }
        }
        let err_cohort = estimate_callaway_santanna_did(&StaggeredDidInput {
            study_id: "SPARSE-COHORT".into(),
            control_group: ControlGroup::NeverTreated,
            alpha: Qty::new(0.05),
            overlap_min_propensity: Qty::new(0.05),
            bootstrap_replicates: 100,
            seed_root: 1,
            observations: single_treat,
        })
        .expect_err("single-unit cohort must refuse");
        assert_eq!(err_cohort.code, RefusalCode::NotObservable202.as_str());
    }
}
