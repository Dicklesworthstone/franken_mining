//! Determinism: BitwisePortable
//! Hierarchical Empirical-Bayes / James–Stein Covariate-Adjusted Crew Productivity Shrinkage
//! (`NB-23.3` / `bd-s7mp.3`, plan §19.6, `G-MUST-1`, `G-MUST-5`).
//!
//! # Statistical Model & Privacy Guard
//! - Operates strictly on pseudonymous crew tokens (`CREW-A1`, etc.), refusing any personal name,
//!   email, phone, or individual employee identifier at ingest (`G-MUST-1`, `FMINE-REF-109`).
//! - Adjusts shift productivity `Y_{c,s}` for operational covariates (`haul_distance_km`,
//!   `rock_hardness_bwi`, `equipment_availability`) via pooled centered OLS regression.
//! - Computes within-crew variance `σ̂_w²` and restricted ANOVA / DerSimonian–Laird between-crew
//!   variance `τ̂² >= 0`, emitting exact normal-normal Empirical-Bayes posterior means:
//!
//!   `B_c = v_c / (v_c + τ̂²)`, `θ̂_c^{EB} = (1 − B_c) r̄_c + B_c μ̂_0`, and
//!   `sd_post(θ_c) = sqrt(v_c τ̂² / (v_c + τ̂²))` where `v_c = σ̂_w² / n_c`.
//! - Never emits individual operator leaderboards (`G-MUST-5`); permanently sets
//!   `regulatory_compliance_claim = false` and `execution_authorized = false` (`INV-002`).

use std::collections::BTreeMap;

use fmine_core::codec::Encoder;
use fmine_core::det::sqrt;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_units::Qty;

use crate::productivity::enforce_pseudonymous_token;
use crate::{CovariateUnit, ProductivityUnit, ShrinkageWeight, VarianceUnit};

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

/// One shift-level crew productivity observation with strictly pseudonymous `crew_token`.
#[derive(Debug, Clone, PartialEq)]
pub struct CrewShiftObservation {
    pub crew_token: String,
    pub shift_id: String,
    pub productivity: Qty<ProductivityUnit>,
    pub haul_distance_km: Qty<CovariateUnit>,
    pub rock_hardness_bwi: Qty<CovariateUnit>,
    pub equipment_availability: Qty<CovariateUnit>,
}

/// Input specification for Empirical-Bayes covariate-adjusted crew productivity (`§19.6`).
#[derive(Debug, Clone, PartialEq)]
pub struct CrewProductivityInput {
    pub site_id: String,
    pub observations: Vec<CrewShiftObservation>,
}

/// Posterior Empirical-Bayes productivity summary for one pseudonymous crew token.
#[derive(Debug, Clone, PartialEq)]
pub struct CrewEbEstimate {
    pub crew_token: String,
    pub shift_count: usize,
    pub raw_adjusted_mean: Qty<ProductivityUnit>,
    pub eb_posterior_mean: Qty<ProductivityUnit>,
    pub eb_posterior_sd: Qty<ProductivityUnit>,
    /// Exact shrinkage weight `B_c = v_c / (v_c + τ̂²) ∈ [0, 1]` toward grand mean `μ̂_0`.
    pub shrinkage_weight: Qty<ShrinkageWeight>,
}

/// Complete Hierarchical Empirical-Bayes crew productivity report (`NB-23.3`, `G-MUST-1`, `INV-002`).
#[derive(Debug, Clone, PartialEq)]
pub struct CrewProductivityReport {
    pub site_id: String,
    pub crew_count: usize,
    pub total_shifts: usize,
    pub grand_mean: Qty<ProductivityUnit>,
    pub within_crew_variance: Qty<VarianceUnit>,
    pub between_crew_tau_sq: Qty<VarianceUnit>,
    /// Fitted OLS covariate slopes `[β_haul_distance, β_rock_hardness, β_equipment_availability]`.
    pub covariate_betas: [Qty<ProductivityUnit>; 3],
    pub crew_estimates: Vec<CrewEbEstimate>,
    pub evidence_class: EvidenceClass,
    pub regulatory_compliance_claim: bool,
    pub execution_authorized: bool,
    pub digest_hex: String,
}

/// Fit pooled within-centered OLS slopes `β` for non-constant covariates using rank-revealing
/// Cholesky selection on the 3×3 symmetric PSD normal matrix `X'X`.
///
/// Returns `(betas, fitted_rank)` where linearly redundant / collinear covariates are dropped
/// individually rather than zeroing out linearly independent covariates, and `fitted_rank` counts
/// the exact number of linearly independent varying covariates fitted (for exact within-crew DF).
fn fit_within_crew_covariate_betas(groups: &[Vec<(f64, [f64; 3])>]) -> ([f64; 3], usize) {
    // Within-crew demeaning removes crew fixed effects cleanly so β is unbiased even if covariates
    // correlate with crew assignments!
    let mut xtx = [0.0_f64; 9];
    let mut xty = [0.0_f64; 3];
    for obs in groups {
        let nf = obs.len() as f64;
        if nf <= 1.0 {
            continue;
        }
        let y_bar: f64 = obs.iter().map(|(y, _)| *y).sum::<f64>() / nf;
        let mut x_bar = [0.0_f64; 3];
        for (_, x) in obs {
            for k in 0..3 {
                x_bar[k] += x[k] / nf;
            }
        }
        for (y, x) in obs {
            let dy = *y - y_bar;
            let dx = [x[0] - x_bar[0], x[1] - x_bar[1], x[2] - x_bar[2]];
            for r in 0..3 {
                xty[r] += dx[r] * dy;
                for c in 0..3 {
                    xtx[r * 3 + c] += dx[r] * dx[c];
                }
            }
        }
    }

    // Greedily build a maximal linearly independent subset via incremental Cholesky on PSD X'X.
    let mut selected = Vec::with_capacity(3);
    let mut l_mat = Vec::<[f64; 3]>::with_capacity(3);
    for k in 0..3 {
        let diag_k = xtx[k * 3 + k];
        if !diag_k.is_finite() || diag_k <= 1e-12 {
            continue;
        }
        let r_idx = selected.len();
        let mut row = [0.0_f64; 3];
        let mut sq_sum = 0.0_f64;
        for (j, &sel_j) in selected.iter().enumerate() {
            let mut s = xtx[k * 3 + sel_j];
            for p in 0..j {
                s -= row[p] * l_mat[j][p];
            }
            let val = s / l_mat[j][j];
            row[j] = val;
            sq_sum += val * val;
        }
        let schur = diag_k - sq_sum;
        if schur.is_finite() && schur > 1e-12 * diag_k.max(1.0) {
            row[r_idx] = sqrt(schur);
            selected.push(k);
            l_mat.push(row);
        }
    }

    let m = selected.len();
    if m == 0 {
        return ([0.0; 3], 0);
    }
    let mut z = [0.0_f64; 3];
    for i in 0..m {
        let mut s = xty[selected[i]];
        for j in 0..i {
            s -= l_mat[i][j] * z[j];
        }
        z[i] = s / l_mat[i][i];
    }
    let mut sol = [0.0_f64; 3];
    for i in (0..m).rev() {
        let mut s = z[i];
        for j in (i + 1)..m {
            s -= l_mat[j][i] * sol[j];
        }
        sol[i] = s / l_mat[i][i];
    }

    let mut betas = [0.0_f64; 3];
    for (idx, &k) in selected.iter().enumerate() {
        if sol[idx].is_finite() {
            betas[k] = sol[idx];
        }
    }
    (betas, m)
}

/// Evaluate Hierarchical Empirical-Bayes covariate-adjusted crew productivity shrinkage (`NB-23.3`).
pub fn evaluate_crew_eb_productivity(
    input: &CrewProductivityInput,
) -> Result<CrewProductivityReport, Refusal> {
    enforce_pseudonymous_token(&input.site_id, "site_id")?;
    if input.observations.is_empty() {
        return Err(not_obs_err("eb_shrinkage: observations must be non-empty"));
    }

    let mut by_crew: BTreeMap<String, BTreeMap<String, (f64, [f64; 3])>> = BTreeMap::new();
    for obs in &input.observations {
        enforce_pseudonymous_token(&obs.crew_token, "crew_token")?;
        enforce_pseudonymous_token(&obs.shift_id, "shift_id")?;
        let y = obs.productivity.value();
        let x = [
            obs.haul_distance_km.value(),
            obs.rock_hardness_bwi.value(),
            obs.equipment_availability.value(),
        ];
        if !y.is_finite() || !x.iter().all(|v| v.is_finite()) {
            return Err(domain_err(
                "eb_shrinkage: productivity and covariates must be finite",
            ));
        }
        if x[0] < 0.0 || x[1] < 0.0 || !(0.0..=1.0).contains(&x[2]) {
            return Err(domain_err(
                "eb_shrinkage: haul_distance >= 0, rock_hardness >= 0, equipment_availability in [0, 1]",
            ));
        }
        let shifts = by_crew.entry(obs.crew_token.clone()).or_default();
        if shifts.insert(obs.shift_id.clone(), (y, x)).is_some() {
            return Err(domain_err(format!(
                "eb_shrinkage: duplicate observation for crew '{}' shift '{}'",
                obs.crew_token, obs.shift_id
            )));
        }
    }

    let k_crews = by_crew.len();
    let total_n = input.observations.len();
    if k_crews < 2 {
        return Err(not_obs_err(
            "eb_shrinkage: requires at least 2 pseudonymous crews for hierarchical partial pooling",
        ));
    }
    let mut x_global_sum = [0.0_f64; 3];
    let mut crew_keys = Vec::with_capacity(k_crews);
    let mut crew_groups = Vec::with_capacity(k_crews);
    for (crew, shift_map) in by_crew {
        if shift_map.len() < 2 {
            return Err(not_obs_err(format!(
                "eb_shrinkage: crew '{crew}' has {} shift (< 2 required for within-crew variance)",
                shift_map.len()
            )));
        }
        // Canonical (crew_token, shift_id) order ensures bit-identical summation under row permutations (INV-010).
        let rows: Vec<(f64, [f64; 3])> = shift_map.into_values().collect();
        for (_, x) in &rows {
            for k in 0..3 {
                x_global_sum[k] += x[k];
            }
        }
        crew_keys.push(crew);
        crew_groups.push(rows);
    }

    let x_global_mean = [
        x_global_sum[0] / total_n as f64,
        x_global_sum[1] / total_n as f64,
        x_global_sum[2] / total_n as f64,
    ];
    let (betas, fitted_rank) = fit_within_crew_covariate_betas(&crew_groups);

    // Compute covariate-adjusted residuals r_{c,s} = Y_{c,s} - β·(x_{c,s} - x̄_global).
    let mut adj_means = Vec::with_capacity(k_crews);
    let mut counts = Vec::with_capacity(k_crews);
    let mut ss_within = 0.0_f64;
    let mut df_within = 0usize;

    for rows in &crew_groups {
        let nc = rows.len();
        let adj: Vec<f64> = rows
            .iter()
            .map(|(y, x)| {
                *y - betas[0] * (x[0] - x_global_mean[0])
                    - betas[1] * (x[1] - x_global_mean[1])
                    - betas[2] * (x[2] - x_global_mean[2])
            })
            .collect();
        let mean_c = adj.iter().sum::<f64>() / nc as f64;
        for &r in &adj {
            let d = r - mean_c;
            ss_within += d * d;
        }
        df_within += nc - 1;
        adj_means.push(mean_c);
        counts.push(nc);
    }

    // Subtract exact fitted covariate rank from within-group degrees of freedom (even when an
    // estimated OLS slope happens to equal zero).
    let eff_df = df_within.saturating_sub(fitted_rank).max(1);
    let sigma_w_sq = ss_within / eff_df as f64;

    // One-way random-effects ANOVA / DerSimonian-Laird unbiased between-crew variance τ̂²:
    //   MS_between = Σ n_c (r̄_c - r̄_grand)² / (K - 1)
    //   n_0 = (N - Σ n_c² / N) / (K - 1)   (equals n identically on balanced panels!)
    //   τ̂² = max(0, (MS_between - σ̂_w²) / n_0)
    let grand_mean: f64 = adj_means
        .iter()
        .zip(counts.iter())
        .map(|(&m, &nc)| m * nc as f64)
        .sum::<f64>()
        / total_n as f64;
    let ss_between: f64 = adj_means
        .iter()
        .zip(counts.iter())
        .map(|(&m, &nc)| {
            let d = m - grand_mean;
            nc as f64 * d * d
        })
        .sum();
    let ms_between = ss_between / (k_crews - 1) as f64;
    let sum_n_sq: f64 = counts.iter().map(|&nc| (nc as f64) * (nc as f64)).sum();
    let n0 = (total_n as f64 - sum_n_sq / total_n as f64) / (k_crews - 1) as f64;
    let tau_sq = if n0 > 1e-12 {
        ((ms_between - sigma_w_sq) / n0).max(0.0)
    } else {
        0.0
    };

    // Precision-weighted empirical grand mean μ̂_0 = Σ w_c r̄_c / Σ w_c with w_c = 1 / (v_c + τ̂²).
    let mut prec_sum = 0.0_f64;
    let mut prec_mean_sum = 0.0_f64;
    for (&m, &nc) in adj_means.iter().zip(counts.iter()) {
        let vc = sigma_w_sq / nc as f64;
        let denom = vc + tau_sq;
        let w = if denom > 1e-15 {
            1.0 / denom
        } else {
            nc as f64
        };
        prec_sum += w;
        prec_mean_sum += w * m;
    }
    let mu0 = if prec_sum > 1e-15 {
        prec_mean_sum / prec_sum
    } else {
        grand_mean
    };

    let mut crew_estimates = Vec::with_capacity(k_crews);
    for ((crew_token, &mean_c), &nc) in crew_keys.iter().zip(adj_means.iter()).zip(counts.iter()) {
        let vc = sigma_w_sq / nc as f64;
        let (b_c, post_var) = if vc + tau_sq <= 1e-15 {
            (0.0, 0.0)
        } else {
            (vc / (vc + tau_sq), (vc * tau_sq) / (vc + tau_sq))
        };
        let eb_mean = (1.0 - b_c) * mean_c + b_c * mu0;
        crew_estimates.push(CrewEbEstimate {
            crew_token: crew_token.clone(),
            shift_count: nc,
            raw_adjusted_mean: Qty::new(mean_c),
            eb_posterior_mean: Qty::new(eb_mean),
            eb_posterior_sd: Qty::new(sqrt(post_var.max(0.0))),
            shrinkage_weight: Qty::new(b_c),
        });
    }

    let mut enc = Encoder::new_frame(*b"MEBS", 1);
    enc.put_str(&input.site_id);
    enc.put_u64(k_crews as u64);
    enc.put_u64(total_n as u64);
    enc.put_u64(canon_bits(mu0));
    enc.put_u64(canon_bits(sigma_w_sq));
    enc.put_u64(canon_bits(tau_sq));
    for est in &crew_estimates {
        enc.put_str(&est.crew_token);
        enc.put_u64(canon_bits(est.eb_posterior_mean.value()));
        enc.put_u64(canon_bits(est.shrinkage_weight.value()));
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(CrewProductivityReport {
        site_id: input.site_id.clone(),
        crew_count: k_crews,
        total_shifts: total_n,
        grand_mean: Qty::new(mu0),
        within_crew_variance: Qty::new(sigma_w_sq),
        between_crew_tau_sq: Qty::new(tau_sq),
        covariate_betas: [Qty::new(betas[0]), Qty::new(betas[1]), Qty::new(betas[2])],
        crew_estimates,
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
    fn balanced_normal_normal_eb_matches_closed_form_shrinkage_exact() {
        // Balanced panel: 4 crews × 4 shifts = 16 shifts, constant covariates so no covariate df loss.
        // Crew means: 94, 98, 102, 106 (grand mean = 100).
        // Within-crew offsets: [-2, -2, +2, +2] => SS_within per crew = 16, total SS_within = 64,
        // df_within = 12 => sigma_w^2 = 64 / 12 = 16/3, v_c = sigma_w^2 / 4 = 4/3.
        // SS_between = 4 * (36 + 4 + 4 + 36) = 320, MS_between = 320 / 3.
        // tau^2 = (MS_between - sigma_w^2) / 4 = (320/3 - 16/3) / 4 = (304/3) / 4 = 76/3.
        // Exact B_c = v_c / (v_c + tau^2) = (4/3) / (4/3 + 76/3) = 4 / 80 = 0.05!
        let means = [94.0, 98.0, 102.0, 106.0];
        let offsets = [-2.0, -2.0, 2.0, 2.0];
        let mut obs = Vec::new();
        for (ci, &m) in means.iter().enumerate() {
            for (si, &off) in offsets.iter().enumerate() {
                obs.push(CrewShiftObservation {
                    crew_token: format!("CREW-{ci}"),
                    shift_id: format!("SH-{ci}-{si}"),
                    productivity: Qty::new(m + off),
                    haul_distance_km: Qty::new(4.0),
                    rock_hardness_bwi: Qty::new(14.0),
                    equipment_availability: Qty::new(0.88),
                });
            }
        }
        let rep = evaluate_crew_eb_productivity(&CrewProductivityInput {
            site_id: "SITE-BALANCED".into(),
            observations: obs,
        })
        .expect("balanced EB");
        assert!((rep.grand_mean.value() - 100.0).abs() <= 1e-12);
        assert!((rep.within_crew_variance.value() - 16.0 / 3.0).abs() <= 1e-12);
        assert!((rep.between_crew_tau_sq.value() - 76.0 / 3.0).abs() <= 1e-12);
        for (est, &m) in rep.crew_estimates.iter().zip(means.iter()) {
            assert!((est.shrinkage_weight.value() - 0.05).abs() <= 1e-12);
            let expected_eb = 0.95 * m + 0.05 * 100.0;
            assert!((est.eb_posterior_mean.value() - expected_eb).abs() <= 1e-12);
        }
        assert!(!rep.regulatory_compliance_claim && !rep.execution_authorized);
    }

    #[test]
    fn eb_refuses_single_shift_crew_with_fmine_ref_202() {
        let obs = vec![
            CrewShiftObservation {
                crew_token: "CREW-A".into(),
                shift_id: "S1".into(),
                productivity: Qty::new(100.0),
                haul_distance_km: Qty::new(3.0),
                rock_hardness_bwi: Qty::new(12.0),
                equipment_availability: Qty::new(0.85),
            },
            CrewShiftObservation {
                crew_token: "CREW-A".into(),
                shift_id: "S2".into(),
                productivity: Qty::new(102.0),
                haul_distance_km: Qty::new(3.0),
                rock_hardness_bwi: Qty::new(12.0),
                equipment_availability: Qty::new(0.85),
            },
            CrewShiftObservation {
                crew_token: "CREW-B".into(),
                shift_id: "S3".into(),
                productivity: Qty::new(98.0),
                haul_distance_km: Qty::new(3.0),
                rock_hardness_bwi: Qty::new(12.0),
                equipment_availability: Qty::new(0.85),
            },
        ];
        let err = evaluate_crew_eb_productivity(&CrewProductivityInput {
            site_id: "SITE-SPARSE".into(),
            observations: obs,
        })
        .expect_err("single-shift crew must refuse");
        assert_eq!(err.code, RefusalCode::NotObservable202.as_str());
    }

    #[test]
    fn eb_preserves_independent_slope_under_collinearity_counts_exact_df_and_refuses_duplicates() {
        // Covariate 1 (rock_hardness_bwi) and Covariate 2 (equipment_availability) are perfectly
        // collinear (bwi = 10 * avail), while Covariate 0 (haul_distance_km) is orthogonal with
        // true slope -5.0. Rank-revealing selection must preserve beta_0 = -5.0 instead of zeroing all!
        let mut obs = Vec::new();
        for c in 0..3usize {
            let base = 100.0 + c as f64 * 10.0;
            let patterns = [
                (2.0, 0.70, -1.0),
                (4.0, 0.70, 1.0),
                (2.0, 0.90, 1.0),
                (4.0, 0.90, -1.0),
            ];
            for (s, &(haul, avail, eps)) in patterns.iter().enumerate() {
                let bwi = 10.0 * avail;
                obs.push(CrewShiftObservation {
                    crew_token: format!("CREW-{c}"),
                    shift_id: format!("SH-{s}"),
                    productivity: Qty::new(base - 5.0 * haul + eps),
                    haul_distance_km: Qty::new(haul),
                    rock_hardness_bwi: Qty::new(bwi),
                    equipment_availability: Qty::new(avail),
                });
            }
        }
        let rep = evaluate_crew_eb_productivity(&CrewProductivityInput {
            site_id: "SITE-COLLIN".into(),
            observations: obs.clone(),
        })
        .expect("collinear EB solve");
        let mut rev_obs = obs.clone();
        rev_obs.reverse();
        let rep_rev = evaluate_crew_eb_productivity(&CrewProductivityInput {
            site_id: "SITE-COLLIN".into(),
            observations: rev_obs,
        })
        .expect("reversed EB solve");
        assert_eq!(
            rep.digest_hex, rep_rev.digest_hex,
            "INV-010 bit-identical EB shrinkage under observation permutation"
        );
        assert!(
            (rep.covariate_betas[0].value() + 5.0).abs() <= 1e-10,
            "independent haul slope must be recovered: got {}",
            rep.covariate_betas[0].value()
        );
        // 3 crews * (4 - 1) = 9 within-crew df, minus 2 linearly independent varying covariates
        // (haul and bwi, even though bwi has true slope 0.0!) => eff_df = 7.
        // Residual sum of squares = 3 * 4 * 1^2 = 12.0 => sigma_w_sq = 12 / 7.
        let expected_sw2 = 12.0 / 7.0;
        assert!(
            (rep.within_crew_variance.value() - expected_sw2).abs() <= 1e-10,
            "expected sigma_w^2 = {expected_sw2}, got {}",
            rep.within_crew_variance.value()
        );

        // Duplicate (crew_token, shift_id) must refuse with FMINE-REF-109.
        let mut dup = obs;
        dup.push(dup[0].clone());
        let err = evaluate_crew_eb_productivity(&CrewProductivityInput {
            site_id: "SITE-DUP".into(),
            observations: dup,
        })
        .expect_err("duplicate crew+shift must refuse");
        assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.as_str());
    }
}
