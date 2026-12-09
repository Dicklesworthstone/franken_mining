//! Determinism: DeterministicPerIsa
//! Sealed-truth synthetic exploration district generator, Simulation-Based Calibration (SBC),
//! and undiscovered count / contained-metal empirical coverage harness (`BD-234`, `GATE-LODE-P1`,
//! `PO-LODE-7`, plan §11.10 & §33.3).
//!
//! Each replicate draws a true 2D SPDE–Matérn($\nu = 1$) latent field $w^* \sim \mathcal{N}(0, Q^{-1})$,
//! simulates thinned observed deposits $Y_{\text{obs}} \sim \text{Poisson}(a \lambda^* \pi)$ and
//! hidden undiscovered deposits $N_{\text{undisc}} \sim \text{Poisson}(a \lambda^* (1 - \pi))$ with
//! heavy-tailed spliced lognormal–GPD marks, seals all ground truth inside [`SealedTruth`]
//! (`GATE-GEN-01`), runs `fmine-infer` strictly on observations, and scores rank uniformity
//! ($\chi^2 p > 0.01$) and 80% coverage within $\pm 3$ percentage points over $\ge 200$ replicates.

use fmine_calib::CalibrationFlag;
use fmine_core::codec::Encoder;
use fmine_core::det;
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_crs::CrsId;
use fmine_explore::model::{CoverageConfidence, Ingredient};
use fmine_infer::{
    GradeTonnageMarkModel, IngredientProxy, LaplaceConfig, MineralSystemsPrior, NodeObservation,
    Polygon2D, Qty, Real, RegularMesh2D, SpdeParams, SplicedLognormalGpd, ThinnedCoxModel,
    assemble_k_csr, detection_probability_from_hazard, fit_cox_laplace,
    sample_spde_prior_with_factor,
};

#[inline]
const fn real(v: f64) -> Real {
    Real::new(Qty::new(v))
}
use fmine_numerics::sparse::direct::{DirectOrdering, LdltFactor, LdltOptions, SymbolicLdlt};

use crate::GenError;
use crate::sbc::{
    SbcConfig, SbcCoverageRow, SbcDiagnosis, SbcReplicate, SbcReport, evaluate_sbc_replicates,
    sample_poisson,
};
use crate::seal::{SealKey, SealedTruth};

/// Minimum number of synthetic district replicates mandated by `GATE-LODE-P1` / `PO-LODE-7`.
pub const GATE_LODE_P1_MIN_REPLICATES: usize = 200;

/// Maximum permitted absolute deviation from nominal 80% coverage (`±3` percentage points, `PO-LODE-7`).
pub const GATE_LODE_P1_MAX_COVERAGE_ERR: f64 = 0.03;

/// Minimum required SBC Pearson $\chi^2$ uniformity p-value (`p > 0.01`, `GATE-LODE-P1`).
pub const GATE_LODE_P1_MIN_CHI2_P: f64 = 0.01;

/// Partition tag `"DSTW"` (`0x4453_5457`) for synthetic district truth simulation.
const DISTRICT_TRUTH_PARTITION: u32 = 0x4453_5457;
/// Partition tag `"DSTP"` (`0x4453_5450`) for posterior predictive count/mark simulation.
const DISTRICT_PRED_PARTITION: u32 = 0x4453_5450;

/// Configuration for a synthetic exploration district world (`BD-234`, plan §33.3).
#[derive(Debug, Clone, PartialEq)]
pub struct SyntheticDistrictConfig {
    pub mesh: RegularMesh2D,
    pub spde: SpdeParams,
    pub prior: MineralSystemsPrior,
    /// Per-node true cumulative detection hazard $H_i \ge 0$ (shallow vs deep transported cover).
    pub hazards: Vec<f64>,
    pub mark_model: GradeTonnageMarkModel,
    pub query_polygon: Polygon2D,
    /// Number of Perturb-and-Map Laplace proposals per replicate for exact importance resampling.
    pub n_is_proposals: usize,
}

impl SyntheticDistrictConfig {
    /// Canonical `GATE-LODE-P1` synthetic district (`5 x 5` planar UTM11N grid on `[0, 40] x [0, 40]` km,
    /// shallow western half `H = 1.2` vs deep-cover eastern half `H = 0.35`, mineral-systems
    /// `Source` + `Trap` noisy-AND prior, spliced lognormal–GPD marks).
    pub fn canonical_district() -> Result<Self, GenError> {
        let mesh = RegularMesh2D::new(
            CrsId::NGM_UTM11N,
            real(0.0),
            real(0.0),
            5,
            5,
            real(10.0),
            real(10.0),
        )
        .map_err(|e| GenError::InvalidConfig {
            field: "district.mesh",
            detail: e.what,
        })?;
        let n = mesh.n_nodes();
        let mut source_odds = Vec::with_capacity(n);
        let mut trap_odds = Vec::with_capacity(n);
        let mut hazards = Vec::with_capacity(n);
        for iy in 0..mesh.ny {
            for ix in 0..mesh.nx {
                let (x, y) = mesh.node_coord(ix, iy);
                source_odds.push(Qty::new(1.5 + 0.01 * (x.value() - 20.0)));
                trap_odds.push(Qty::new(1.0 + 0.01 * (y.value() - 20.0)));
                // Shallow western ground (H = 1.2, pi ≈ 0.70) vs deep transported cover east (H = 0.35, pi ≈ 0.30).
                let h = if ix < 2 {
                    1.2
                } else if ix == 2 {
                    0.75
                } else {
                    0.35
                };
                hazards.push(h);
            }
        }
        // Baseline calibrated so expected total deposits ≈ 40 across 1,600 km^2 (~20 observed, ~20 undiscovered).
        let prior = MineralSystemsPrior::with_ingredients(
            real(-3.175),
            vec![
                IngredientProxy {
                    ingredient: Ingredient::Source,
                    log_odds_per_node: source_odds,
                },
                IngredientProxy {
                    ingredient: Ingredient::Trap,
                    log_odds_per_node: trap_odds,
                },
            ],
        )
        .map_err(|e| GenError::InvalidConfig {
            field: "district.prior",
            detail: e.what,
        })?;
        let spde =
            SpdeParams::new(real(20.0), real(0.45)).map_err(|e| GenError::InvalidConfig {
                field: "district.spde",
                detail: e.what,
            })?;
        let tonnage = SplicedLognormalGpd::new(
            real(det::ln(25.0)),
            real(0.9),
            real(100.0),
            real(0.20),
            real(60.0),
        )
        .map_err(|e| GenError::InvalidConfig {
            field: "district.tonnage",
            detail: e.what,
        })?;
        let mark_model = GradeTonnageMarkModel {
            tonnage,
            log_grade_mean: Qty::new(det::ln(2.0)),
            log_grade_sd: Qty::new(0.30),
            grade_tonnage_corr: Qty::new(-0.15),
            max_depth_m: Qty::new(600.0),
            post_discovery_growth: Qty::new(1.0),
        };
        mark_model.validate().map_err(|e| GenError::InvalidConfig {
            field: "district.mark_model",
            detail: e.what,
        })?;
        let query_polygon = Polygon2D::rect(
            CrsId::NGM_UTM11N,
            real(0.0),
            real(0.0),
            real(40.0),
            real(40.0),
        )
        .map_err(|e| GenError::InvalidConfig {
            field: "district.query_polygon",
            detail: e.what,
        })?;
        Ok(Self {
            mesh,
            spde,
            prior,
            hazards,
            mark_model,
            query_polygon,
            n_is_proposals: 400,
        })
    }

    /// Validate all dimensions, hazards, mark model, and polygon CRS.
    pub fn validate(&self) -> Result<(), GenError> {
        self.mesh.validate().map_err(|e| GenError::InvalidConfig {
            field: "district.mesh",
            detail: e.what,
        })?;
        self.spde.validate().map_err(|e| GenError::InvalidConfig {
            field: "district.spde",
            detail: e.what,
        })?;
        let n = self.mesh.n_nodes();
        if self.hazards.len() != n {
            return Err(GenError::InvalidConfig {
                field: "district.hazards",
                detail: format!(
                    "hazards length {} != mesh.n_nodes() {n}",
                    self.hazards.len()
                ),
            });
        }
        for (idx, &h) in self.hazards.iter().enumerate() {
            if !h.is_finite() || h < 0.0 {
                return Err(GenError::InvalidConfig {
                    field: "district.hazards",
                    detail: format!("hazards[{idx}] = {h} must be finite and >= 0"),
                });
            }
        }
        self.prior
            .evaluate_log_offset(n)
            .map_err(|e| GenError::InvalidConfig {
                field: "district.prior",
                detail: e.what,
            })?;
        self.mark_model
            .validate()
            .map_err(|e| GenError::InvalidConfig {
                field: "district.mark_model",
                detail: e.what,
            })?;
        let poly_weights = self
            .mesh
            .polygon_node_weights(&self.query_polygon)
            .map_err(|e| GenError::InvalidConfig {
                field: "district.query_polygon",
                detail: e.what,
            })?;
        if poly_weights.is_empty() {
            return Err(GenError::InvalidConfig {
                field: "district.query_polygon",
                detail: "query_polygon has zero overlap with mesh".to_string(),
            });
        }
        if self.n_is_proposals < 16 {
            return Err(GenError::InvalidConfig {
                field: "district.n_is_proposals",
                detail: "n_is_proposals must be >= 16".to_string(),
            });
        }
        Ok(())
    }
}

/// Engine-visible observations for one synthetic district replicate (contains ZERO ground truth).
#[derive(Debug, Clone, PartialEq)]
pub struct SyntheticDistrictObservations {
    pub replicate_index: usize,
    pub observed_deposits: Vec<u64>,
    pub hazards: Vec<f64>,
}

/// Ground truth for one synthetic district replicate, sealed inside [`SealedTruth`] (`GATE-GEN-01`).
#[derive(Debug, Clone, PartialEq)]
pub struct SyntheticDistrictTruth {
    pub true_latent_w: Vec<f64>,
    pub center_node_idx: usize,
    pub true_center_w: f64,
    pub true_lambda_undisc: f64,
    pub true_undisc_count: u64,
    pub true_undisc_metal: f64,
}

/// Complete `GATE-LODE-P1` / `PO-LODE-7` evaluation report across `>= 200` synthetic district
/// replicates (`BD-234`, plan §11.10).
#[derive(Debug, Clone, PartialEq)]
pub struct DistrictGateReport {
    pub replicates: usize,
    pub posterior_draws: usize,
    pub mean_is_ess_ratio: f64,
    pub sbc_center_latent: SbcReport,
    pub sbc_lambda_undisc: SbcReport,
    /// Czado–Gneiting–Held (2009) continuity-corrected (`N + U`) SBC report for discrete
    /// undiscovered counts, eliminating closed-integer endpoint conservatism.
    pub sbc_undisc_count: SbcReport,
    pub sbc_undisc_metal: SbcReport,
    /// Continuity-corrected 80% empirical coverage for undiscovered deposit counts (`PO-LODE-7`).
    pub undisc_count_cov_80: SbcCoverageRow,
    /// Raw closed-integer `[q10, q90]` 80% coverage reported transparently alongside the
    /// continuity-corrected count coverage (conservatively `>= 0.80` due to discrete endpoint mass).
    pub raw_closed_integer_count_cov_80: SbcCoverageRow,
    pub undisc_metal_cov_80: SbcCoverageRow,
    pub count_within_3pts: bool,
    pub metal_within_3pts: bool,
    pub gate_lode_p1_passed: bool,
    /// `Calibrated` iff `GATE-LODE-P1` passes; auto-demoted (`Biased`/`Overconfident`) otherwise
    /// (`PO-LODE-7` "If violated: Demote to `Uncalibrated`").
    pub calibration_flag: CalibrationFlag,
    pub report_digest: Digest32,
}

#[inline]
fn canon_f64_bits(v: f64) -> u64 {
    if v == 0.0 {
        0.0_f64.to_bits()
    } else {
        v.to_bits()
    }
}

fn sample_contained_metal(
    rng: &mut PhiloxStream,
    mark: &GradeTonnageMarkModel,
    count: u64,
) -> Result<f64, GenError> {
    let corr = mark.grade_tonnage_corr.value();
    let sqrt_one_minus_r2 = det::sqrt(1.0 - corr * corr);
    let mu_t = mark.tonnage.mu_log_tonnes.value();
    let sd_t = mark.tonnage.sigma_log_tonnes.value();
    let mu_g = mark.log_grade_mean.value();
    let sd_g = mark.log_grade_sd.value();
    let mut sum_metal = 0.0_f64;
    for _ in 0..count {
        let u_t = ((rng.next_u64() >> 11) as f64 + 0.5) * (1.0 / ((1u64 << 53) as f64));
        let u_g = ((rng.next_u64() >> 11) as f64 + 0.5) * (1.0 / ((1u64 << 53) as f64));
        let tonnes = mark
            .tonnage
            .quantile(real(u_t))
            .map_err(|e| GenError::InvalidPrediction { detail: e.what })?
            .value();
        let z_t = (det::ln(tonnes) - mu_t) / sd_t;
        let z_g = corr * z_t + sqrt_one_minus_r2 * det::norm_ppf(u_g);
        let grade = det::exp(mu_g + sd_g * z_g);
        let metal = tonnes * grade;
        if !grade.is_finite() || !metal.is_finite() {
            return Err(GenError::InvalidPrediction {
                detail: "synthetic district grade/metal draw overflowed f64".to_string(),
            });
        }
        sum_metal += metal;
    }
    if !sum_metal.is_finite() {
        return Err(GenError::InvalidPrediction {
            detail: "synthetic district contained-metal draw overflowed f64".to_string(),
        });
    }
    Ok(sum_metal)
}

#[allow(clippy::too_many_arguments)]
fn simulate_one_district(
    config: &SyntheticDistrictConfig,
    k_factor: &LdltFactor,
    areas: &[f64],
    mu: &[f64],
    pi: &[f64],
    poly_weights: &[(usize, f64)],
    center_idx: usize,
    seed_root: u64,
    replicate: usize,
    seal_key: &SealKey,
) -> Result<
    (
        SyntheticDistrictObservations,
        SealedTruth<SyntheticDistrictTruth>,
    ),
    GenError,
> {
    let n = config.mesh.n_nodes();
    let w_true: Vec<f64> = sample_spde_prior_with_factor(
        &config.mesh,
        &config.spde,
        k_factor,
        seed_root,
        replicate as u64,
    )
    .map_err(|e| GenError::InvalidPrediction { detail: e.what })?
    .into_iter()
    .map(Qty::value)
    .collect();

    let mut rng = PhiloxStream::new(RngKey {
        seed_root,
        partition: DISTRICT_TRUTH_PARTITION,
        domain: 0,
        var_group: 0,
        realization: replicate as u32,
        brick: (replicate as u64) >> 32,
    });
    let mut observed = Vec::with_capacity(n);
    for i in 0..n {
        let rate_obs = areas[i] * det::exp(mu[i] + w_true[i]) * pi[i];
        observed.push(sample_poisson(&mut rng, rate_obs)?);
    }

    let mut true_lambda_undisc = 0.0_f64;
    for &(idx, w_area) in poly_weights {
        true_lambda_undisc += w_area * det::exp(mu[idx] + w_true[idx]) * (1.0 - pi[idx]);
    }
    let true_undisc_count = sample_poisson(&mut rng, true_lambda_undisc)?;
    let true_undisc_metal =
        sample_contained_metal(&mut rng, &config.mark_model, true_undisc_count)?;

    let mut enc = Encoder::new_frame(*b"DSTR", 1);
    enc.put_u64(replicate as u64);
    enc.put_u64(center_idx as u64);
    enc.put_u64(w_true.len() as u64);
    for &w in &w_true {
        enc.put_u64(canon_f64_bits(w));
    }
    enc.put_u64(canon_f64_bits(true_lambda_undisc));
    enc.put_u64(true_undisc_count);
    enc.put_u64(canon_f64_bits(true_undisc_metal));
    let truth_bytes = enc.finish();

    let truth = SyntheticDistrictTruth {
        true_center_w: w_true[center_idx],
        true_latent_w: w_true,
        center_node_idx: center_idx,
        true_lambda_undisc,
        true_undisc_count,
        true_undisc_metal,
    };
    let sealed = SealedTruth::seal(
        format!("synthetic-district-rep-{replicate}"),
        seed_root,
        &truth_bytes,
        seal_key,
        truth,
    );
    let obs = SyntheticDistrictObservations {
        replicate_index: replicate,
        observed_deposits: observed,
        hazards: config.hazards.clone(),
    };
    Ok((obs, sealed))
}

/// Core runner shared by the correctly specified thinned engine and the misspecified unthinned
/// negative control (`BD-234`, `GATE-LODE-P1`, `PO-LODE-7`).
fn run_district_sbc_internal(
    config: &SyntheticDistrictConfig,
    sbc_config: &SbcConfig,
    seed_root: u64,
    ignore_thinning_misspecified: bool,
) -> Result<DistrictGateReport, GenError> {
    config.validate()?;
    sbc_config.validate()?;
    if sbc_config.replicates < GATE_LODE_P1_MIN_REPLICATES {
        return Err(GenError::InvalidConfig {
            field: "sbc.replicates",
            detail: format!(
                "GATE-LODE-P1 requires >= {GATE_LODE_P1_MIN_REPLICATES} replicates, got {}",
                sbc_config.replicates
            ),
        });
    }
    if !sbc_config
        .coverage_levels
        .iter()
        .any(|&lvl| (lvl - 0.80).abs() < 1.0e-12)
    {
        return Err(GenError::InvalidConfig {
            field: "sbc.coverage_levels",
            detail: "GATE-LODE-P1 requires 0.80 nominal coverage level in sbc_config".to_string(),
        });
    }

    let n = config.mesh.n_nodes();
    let areas: Vec<f64> = config
        .mesh
        .lump_mass_diag()
        .into_iter()
        .map(Qty::value)
        .collect();
    let mu: Vec<f64> = config
        .prior
        .evaluate_log_offset(n)
        .map_err(|e| GenError::InvalidConfig {
            field: "district.prior",
            detail: e.what,
        })?
        .into_iter()
        .map(Qty::value)
        .collect();
    let mut pi = Vec::with_capacity(n);
    for &h in &config.hazards {
        pi.push(
            detection_probability_from_hazard(real(h))
                .map_err(|e| GenError::InvalidConfig {
                    field: "district.hazards",
                    detail: e.what,
                })?
                .value(),
        );
    }
    let poly_weights: Vec<(usize, f64)> = config
        .mesh
        .polygon_node_weights(&config.query_polygon)
        .map_err(|e| GenError::InvalidConfig {
            field: "district.query_polygon",
            detail: e.what,
        })?
        .into_iter()
        .map(|(i, a)| (i, a.value()))
        .collect();
    let center_idx = config
        .mesh
        .node_index(config.mesh.nx / 2, config.mesh.ny / 2);

    // Pre-factor K once for exact SPDE prior simulation across all replicates.
    let k_csr =
        assemble_k_csr(&config.mesh, &config.spde).map_err(|e| GenError::InvalidConfig {
            field: "district.spde",
            detail: e.what,
        })?;
    let k_sym = SymbolicLdlt::analyze(&k_csr, DirectOrdering::Amd).map_err(|e| {
        GenError::InvalidPrediction {
            detail: format!("SPDE K symbolic LDLT failed: {e}"),
        }
    })?;
    let k_factor =
        k_sym
            .factor(&k_csr, &LdltOptions::default())
            .map_err(|e| GenError::InvalidPrediction {
                detail: format!("SPDE K numeric LDLT failed: {e}"),
            })?;

    let seal_key = SealKey::mint(seed_root, "gate-lode-p1-district-harness");
    let lap_cfg = LaplaceConfig::default();

    let mut latent_reps = Vec::with_capacity(sbc_config.replicates);
    let mut lambda_reps = Vec::with_capacity(sbc_config.replicates);
    let mut count_reps = Vec::with_capacity(sbc_config.replicates);
    let mut raw_count_reps = Vec::with_capacity(sbc_config.replicates);
    let mut metal_reps = Vec::with_capacity(sbc_config.replicates);
    let mut ess_ratio_sum = 0.0_f64;

    for rep in 0..sbc_config.replicates {
        let (obs, sealed_truth) = simulate_one_district(
            config,
            &k_factor,
            &areas,
            &mu,
            &pi,
            &poly_weights,
            center_idx,
            seed_root,
            rep,
            &seal_key,
        )?;

        // Engine sees ONLY observations (never sealed_truth).
        let mut model_obs = Vec::with_capacity(n);
        for i in 0..n {
            // Misspecified unthinned control treats every cell as fully explored (H = 20 => pi ≈ 1)
            // when fitting intensity, committing the §11.2(a) SCAR / pseudo-absence error.
            let engine_hazard = if ignore_thinning_misspecified {
                20.0
            } else {
                obs.hazards[i]
            };
            model_obs.push(NodeObservation {
                cumulative_hazard: Qty::new(engine_hazard),
                coverage: CoverageConfidence::High,
                manski_era_pi_max: Qty::new(0.0),
                observed_deposits: obs.observed_deposits[i],
            });
        }
        let model = ThinnedCoxModel {
            mesh: config.mesh.clone(),
            spde: config.spde,
            prior: config.prior.clone(),
            observations: model_obs,
        };
        let fit = fit_cox_laplace(&model, &lap_cfg)
            .map_err(|e| GenError::InvalidPrediction { detail: e.what })?;
        fit.certificate
            .require_certified(real(lap_cfg.grad_inf_tol.value()))
            .map_err(|e| GenError::InvalidPrediction { detail: e.what })?;

        let rep_seed = seed_root ^ ((rep as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let (post_draws, ess_ratio) = fit
            .sample_importance_weighted_posterior(
                config.n_is_proposals,
                sbc_config.posterior_draws,
                rep_seed,
            )
            .map_err(|e| GenError::InvalidPrediction { detail: e.what })?;
        ess_ratio_sum += ess_ratio.value();

        let mut pred_rng = PhiloxStream::new(RngKey {
            seed_root,
            partition: DISTRICT_PRED_PARTITION,
            domain: 0,
            var_group: 0,
            realization: rep as u32,
            brick: (rep as u64) >> 32,
        });
        let mut center_draws = Vec::with_capacity(sbc_config.posterior_draws);
        let mut lam_draws = Vec::with_capacity(sbc_config.posterior_draws);
        let mut cnt_draws = Vec::with_capacity(sbc_config.posterior_draws);
        let mut raw_cnt_draws = Vec::with_capacity(sbc_config.posterior_draws);
        let mut met_draws = Vec::with_capacity(sbc_config.posterior_draws);

        for w_draw in &post_draws {
            center_draws.push(w_draw[center_idx].value());
            let mut lam_u = 0.0_f64;
            for &(idx, w_area) in &poly_weights {
                lam_u += w_area * det::exp(mu[idx] + w_draw[idx].value()) * (1.0 - pi[idx]);
            }
            lam_draws.push(lam_u);
            let pred_cnt = sample_poisson(&mut pred_rng, lam_u)?;
            let pred_met = sample_contained_metal(&mut pred_rng, &config.mark_model, pred_cnt)?;
            // Czado–Gneiting–Held (2009) continuity-corrected discrete PIT jitter U ~ Uniform(0, 1).
            let u_jitter =
                ((pred_rng.next_u64() >> 11) as f64 + 0.5) * (1.0 / ((1u64 << 53) as f64));
            cnt_draws.push((pred_cnt as f64) + u_jitter);
            raw_cnt_draws.push(pred_cnt as f64);
            met_draws.push(pred_met);
        }

        // Open sealed truth exclusively at scoring time (`GATE-GEN-01`).
        let truth = sealed_truth.open(&seal_key)?;
        let u_truth_jitter =
            ((pred_rng.next_u64() >> 11) as f64 + 0.5) * (1.0 / ((1u64 << 53) as f64));
        latent_reps.push(SbcReplicate {
            prior_draw: truth.true_center_w,
            posterior_draws: center_draws,
        });
        lambda_reps.push(SbcReplicate {
            prior_draw: truth.true_lambda_undisc,
            posterior_draws: lam_draws,
        });
        count_reps.push(SbcReplicate {
            prior_draw: (truth.true_undisc_count as f64) + u_truth_jitter,
            posterior_draws: cnt_draws,
        });
        raw_count_reps.push(SbcReplicate {
            prior_draw: truth.true_undisc_count as f64,
            posterior_draws: raw_cnt_draws,
        });
        metal_reps.push(SbcReplicate {
            prior_draw: truth.true_undisc_metal,
            posterior_draws: met_draws,
        });
    }

    let sbc_center_latent = evaluate_sbc_replicates(sbc_config, &latent_reps, seed_root ^ 0x1111)?;
    let sbc_lambda_undisc = evaluate_sbc_replicates(sbc_config, &lambda_reps, seed_root ^ 0x2222)?;
    let sbc_undisc_count = evaluate_sbc_replicates(sbc_config, &count_reps, seed_root ^ 0x3333)?;
    let sbc_raw_count = evaluate_sbc_replicates(sbc_config, &raw_count_reps, seed_root ^ 0x3334)?;
    let sbc_undisc_metal = evaluate_sbc_replicates(sbc_config, &metal_reps, seed_root ^ 0x4444)?;

    let undisc_count_cov_80 = sbc_undisc_count
        .coverage
        .iter()
        .find(|r| (r.nominal - 0.80).abs() < 1.0e-12)
        .cloned()
        .ok_or_else(|| GenError::InvalidConfig {
            field: "sbc.coverage_levels",
            detail: "missing 0.80 coverage row for undiscovered count".to_string(),
        })?;
    let raw_closed_integer_count_cov_80 = sbc_raw_count
        .coverage
        .iter()
        .find(|r| (r.nominal - 0.80).abs() < 1.0e-12)
        .cloned()
        .ok_or_else(|| GenError::InvalidConfig {
            field: "sbc.coverage_levels",
            detail: "missing 0.80 coverage row for raw integer undiscovered count".to_string(),
        })?;
    let undisc_metal_cov_80 = sbc_undisc_metal
        .coverage
        .iter()
        .find(|r| (r.nominal - 0.80).abs() < 1.0e-12)
        .cloned()
        .ok_or_else(|| GenError::InvalidConfig {
            field: "sbc.coverage_levels",
            detail: "missing 0.80 coverage row for undiscovered metal".to_string(),
        })?;

    let count_within_3pts =
        (undisc_count_cov_80.empirical - 0.80).abs() <= GATE_LODE_P1_MAX_COVERAGE_ERR;
    let metal_within_3pts =
        (undisc_metal_cov_80.empirical - 0.80).abs() <= GATE_LODE_P1_MAX_COVERAGE_ERR;
    let sbc_uniform_ok = sbc_center_latent.chi2_p_value > GATE_LODE_P1_MIN_CHI2_P
        && sbc_lambda_undisc.chi2_p_value > GATE_LODE_P1_MIN_CHI2_P
        && sbc_undisc_count.chi2_p_value > GATE_LODE_P1_MIN_CHI2_P
        && sbc_undisc_metal.chi2_p_value > GATE_LODE_P1_MIN_CHI2_P;
    let gate_lode_p1_passed = sbc_uniform_ok && count_within_3pts && metal_within_3pts;

    let calibration_flag = if gate_lode_p1_passed {
        CalibrationFlag::Calibrated
    } else if matches!(sbc_lambda_undisc.diagnosis, SbcDiagnosis::LocationBiased)
        || matches!(sbc_undisc_metal.diagnosis, SbcDiagnosis::LocationBiased)
    {
        CalibrationFlag::Biased
    } else {
        CalibrationFlag::Overconfident
    };
    let mean_is_ess_ratio = ess_ratio_sum / (sbc_config.replicates as f64);

    let mut enc = Encoder::new_frame(*b"LDP1", 1);
    enc.put_u64(sbc_config.replicates as u64);
    enc.put_u64(sbc_config.posterior_draws as u64);
    enc.put_u64(canon_f64_bits(mean_is_ess_ratio));
    enc.put_fixed(&sbc_center_latent.canonical_digest().0);
    enc.put_fixed(&sbc_lambda_undisc.canonical_digest().0);
    enc.put_fixed(&sbc_undisc_count.canonical_digest().0);
    enc.put_fixed(&sbc_raw_count.canonical_digest().0);
    enc.put_fixed(&sbc_undisc_metal.canonical_digest().0);
    enc.put_u8(u8::from(gate_lode_p1_passed));
    enc.put_u8(calibration_flag as u8);
    let report_digest = blake3_hash(&enc.finish());

    Ok(DistrictGateReport {
        replicates: sbc_config.replicates,
        posterior_draws: sbc_config.posterior_draws,
        mean_is_ess_ratio,
        sbc_center_latent,
        sbc_lambda_undisc,
        sbc_undisc_count,
        sbc_undisc_metal,
        undisc_count_cov_80,
        raw_closed_integer_count_cov_80,
        undisc_metal_cov_80,
        count_within_3pts,
        metal_within_3pts,
        gate_lode_p1_passed,
        calibration_flag,
        report_digest,
    })
}

/// Run the sealed-truth `GATE-LODE-P1` / `PO-LODE-7` synthetic-district SBC and empirical-coverage
/// evaluation on the thinned SPDE–GMRF Cox engine (`BD-234`).
pub fn run_synthetic_district_sbc(
    config: &SyntheticDistrictConfig,
    sbc_config: &SbcConfig,
    seed_root: u64,
) -> Result<DistrictGateReport, GenError> {
    run_district_sbc_internal(config, sbc_config, seed_root, false)
}

/// Run the planted misspecification negative control: feeds the same sealed synthetic districts
/// into a naive unthinned engine that ignores effort thinning (`pi_assumed ≈ 1`), proving
/// `GATE-LODE-P1` rejects it and demotes its calibration status (`PO-LODE-7`).
pub fn run_misspecified_unthinned_district_control(
    config: &SyntheticDistrictConfig,
    sbc_config: &SbcConfig,
    seed_root: u64,
) -> Result<DistrictGateReport, GenError> {
    run_district_sbc_internal(config, sbc_config, seed_root, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmine_calib::apply_calibration_gate;
    use fmine_claim::{AdditivityClass, Claim, Confidentiality, Representation, SpatialSupport};
    use fmine_core::anchor::SourceAnchor;
    use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState, KuKind};

    fn gate_sbc_config(replicates: usize) -> SbcConfig {
        SbcConfig {
            replicates,
            posterior_draws: 99,
            bins: 10,
            chi2_alpha: 0.01,
            coverage_levels: vec![0.50, 0.80, 0.90],
            coverage_ci_alpha: 0.01,
        }
    }

    #[test]
    fn test_bd234_gate_lode_p1_synthetic_district_sbc_and_coverage() {
        let cfg = SyntheticDistrictConfig::canonical_district().expect("canonical district");
        let sbc_cfg = gate_sbc_config(400);
        let rep = run_synthetic_district_sbc(&cfg, &sbc_cfg, 0x2026_0234)
            .expect("GATE-LODE-P1 synthetic district SBC run");

        eprintln!(
            "GATE-LODE-P1 (n={}): mean_ess_ratio={:.3}, p_center={:.4}, p_lambda={:.4}, p_count={:.4}, p_metal={:.4}, cov80_count={:.4} ({}/{}), raw_int_cov80={:.4}, cov80_metal={:.4} ({}/{})",
            rep.replicates,
            rep.mean_is_ess_ratio,
            rep.sbc_center_latent.chi2_p_value,
            rep.sbc_lambda_undisc.chi2_p_value,
            rep.sbc_undisc_count.chi2_p_value,
            rep.sbc_undisc_metal.chi2_p_value,
            rep.undisc_count_cov_80.empirical,
            rep.undisc_count_cov_80.covered,
            rep.undisc_count_cov_80.total,
            rep.raw_closed_integer_count_cov_80.empirical,
            rep.undisc_metal_cov_80.empirical,
            rep.undisc_metal_cov_80.covered,
            rep.undisc_metal_cov_80.total,
        );

        assert_eq!(rep.replicates, 400);
        assert!(
            rep.mean_is_ess_ratio > 0.70,
            "expected high Laplace-IS ESS ratio, got {:.3}",
            rep.mean_is_ess_ratio
        );
        assert!(
            rep.sbc_center_latent.chi2_p_value > GATE_LODE_P1_MIN_CHI2_P,
            "center latent SBC chi2 p={:.4} <= 0.01 (hist={:?})",
            rep.sbc_center_latent.chi2_p_value,
            rep.sbc_center_latent.rank_histogram
        );
        assert!(
            rep.sbc_lambda_undisc.chi2_p_value > GATE_LODE_P1_MIN_CHI2_P,
            "lambda_undisc SBC chi2 p={:.4} <= 0.01 (hist={:?})",
            rep.sbc_lambda_undisc.chi2_p_value,
            rep.sbc_lambda_undisc.rank_histogram
        );
        assert!(
            rep.count_within_3pts,
            "undiscovered count 80% coverage {:.4} outside 0.80 +- 0.03",
            rep.undisc_count_cov_80.empirical
        );
        assert!(
            rep.metal_within_3pts,
            "undiscovered metal 80% coverage {:.4} outside 0.80 +- 0.03",
            rep.undisc_metal_cov_80.empirical
        );
        assert!(rep.gate_lode_p1_passed, "GATE-LODE-P1 must pass");
        assert_eq!(rep.calibration_flag, CalibrationFlag::Calibrated);
    }

    #[test]
    fn test_bd234_misspecified_unthinned_engine_fails_gate_and_demotes_claim() {
        let cfg = SyntheticDistrictConfig::canonical_district().expect("canonical district");
        let sbc_cfg = gate_sbc_config(250);
        let bad = run_misspecified_unthinned_district_control(&cfg, &sbc_cfg, 0x2026_0234)
            .expect("misspecified unthinned control run");

        eprintln!(
            "GATE-LODE-P1 misspecified unthinned control (n={}): p_lambda={:.4e}, cov80_count={:.4}, cov80_metal={:.4}, flag={:?}",
            bad.replicates,
            bad.sbc_lambda_undisc.chi2_p_value,
            bad.undisc_count_cov_80.empirical,
            bad.undisc_metal_cov_80.empirical,
            bad.calibration_flag,
        );

        assert!(
            !bad.gate_lode_p1_passed,
            "naive unthinned engine must FAIL GATE-LODE-P1 (count_cov={:.3}, metal_cov={:.3}, p_lam={:.4})",
            bad.undisc_count_cov_80.empirical,
            bad.undisc_metal_cov_80.empirical,
            bad.sbc_lambda_undisc.chi2_p_value
        );
        assert_ne!(bad.calibration_flag, CalibrationFlag::Calibrated);

        // PO-LODE-7: violating SBC/coverage automatically demotes a ModelledCalibrated Claim to
        // ModelledUncalibrated via apply_calibration_gate (NL-8).
        let mut claim = Claim::new(
            "synthetic_district_undisc_metal",
            1000.0_f64,
            "1000.0",
            Representation::Gaussian {
                mean: 1000.0,
                std_dev: 250.0,
            },
            SpatialSupport::PeriodAggregate,
            AdditivityClass::ExtensiveAdditive,
            EvidenceClass::ModelledCalibrated,
            EpistemicStatus::KnownUnknown(KuKind::Parametric),
            KnowledgeState::Estimated,
            Confidentiality::public(),
            vec![],
            vec![],
            vec![SourceAnchor::new(
                "synthetic-district",
                [0x42; 32],
                "district:sbc",
            )],
        );
        apply_calibration_gate(&mut claim, bad.calibration_flag);
        assert_eq!(claim.evidence, EvidenceClass::ModelledUncalibrated);
        assert!(claim.calibration_failed);
    }

    #[test]
    fn test_bd234_synthetic_district_sbc_deterministic_and_refuses_small_n() {
        let cfg = SyntheticDistrictConfig::canonical_district().expect("canonical district");
        // Refuses < 200 replicates (GATE-LODE-P1 floor).
        let too_small = gate_sbc_config(50);
        let err = run_synthetic_district_sbc(&cfg, &too_small, 7)
            .expect_err("< 200 replicates must refuse");
        assert!(matches!(err, GenError::InvalidConfig { .. }));

        // Bitwise identical digests across repeated runs on the same seed.
        let sbc_cfg = gate_sbc_config(200);
        let r1 = run_synthetic_district_sbc(&cfg, &sbc_cfg, 0xABCD_1234).expect("run 1");
        let r2 = run_synthetic_district_sbc(&cfg, &sbc_cfg, 0xABCD_1234).expect("run 2");
        assert_eq!(r1.report_digest, r2.report_digest);

        // Fresh-eyes regressions: disjoint query polygon and invalid struct-literal mesh/spde refuse.
        let mut disjoint_cfg = cfg.clone();
        disjoint_cfg.query_polygon = Polygon2D::rect(
            CrsId::NGM_UTM11N,
            real(500.0),
            real(500.0),
            real(600.0),
            real(600.0),
        )
        .expect("disjoint rect");
        assert!(matches!(
            disjoint_cfg.validate(),
            Err(GenError::InvalidConfig {
                field: "district.query_polygon",
                ..
            })
        ));

        let mut bad_spde_cfg = cfg;
        bad_spde_cfg.spde.range_m = Qty::new(-10.0);
        assert!(matches!(
            bad_spde_cfg.validate(),
            Err(GenError::InvalidConfig {
                field: "district.spde",
                ..
            })
        ));
    }
}
