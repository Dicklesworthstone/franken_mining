//! Lodestar Bayesian chain certification (`fmine-infer`) and tree-matroid drill-portfolio
//! optimization (`fmine-prospect`) read-only CLI slice (`BD-9VSU` / `NB-12`).
//! Determinism: BitwisePortable
//!
//! Public-lane & no-claim boundary (`INV-002`, `INV-007`): runs strictly in public-basis mode
//! (`include_unreleased_mnpi_shift = false`, `FMINE-REF-301` wall respected). Supplies no mineral
//! resource/reserve classification, investment advice, or drilling execution authorization.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use fmine_core::det::{exp, ln, sqrt};
use fmine_core::rand::RngKey;
use fmine_crs::CrsId;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_explore::model::CoverageConfidence;
use fmine_explore::posterior_grid::SearchMode as GridSearchMode;
use fmine_explore::three_part::{
    GradeTonnageDeposit, ThreePartEndowmentSummary, UndiscoveredCountPmf, ks_two_sample_exact,
    simulate_three_part_endowment,
};
use fmine_infer::ad::{LogDensity, Real};
use fmine_infer::cox::{
    LaplaceConfig, MineralSystemsPrior, NodeObservation, ThinnedCoxModel,
    detection_probability_from_hazard, fit_cox_laplace,
};
use fmine_infer::diagnostics::DiagnosticVerdict;
use fmine_infer::nuts::{NutsConfig, sample_nuts};
use fmine_infer::spde::{RegularMesh2D, SpdeParams};
use fmine_infer::{Qty, Scalar};
use fmine_prospect::fourmile::{
    build_fourmile_problem, evaluate_fourmile_refractory_split, fourmile_intercept_anchors,
};
use fmine_prospect::pomdp_voi::{
    SequentialHoleCandidate, SequentialMatroidConstraints, SequentialVoiCertificate,
    SequentialVoiConfig, SequentialVoiProblem, TargetEconomicSpec, UnknownUnknownAllowance,
    optimize_sequential_voi_pomdp,
};
use fmine_prospect::portfolio::{
    OreFeedClass, PortfolioOptimizerConfig, ProcessingShadowValues, optimize_drill_portfolio,
};
use fmine_prospect::{UsdM, UsdPerOz};
use fmine_registry::toml_subset::TomlDoc;
use fmine_units::ExactQty;

use crate::geotech::{
    SliceInput, default_next_actions, fmt_f64, invalid_input, load_worksheet, top_opt_f64,
    top_req_bool, top_req_f64, top_req_u64,
};
use crate::{Envelope, json_string as js};

pub(super) const VERB: &str = "explore portfolio";
pub(super) const USAGE: &str =
    "explore portfolio (--synthetic [--sequential-voi] [--three-part] | --input <worksheet.toml>)";
pub(super) const SCHEMA: &str = "fmine.explore-portfolio.v1";

const NO_CLAIM: &str = "Evaluates public-basis Fourmile drill-portfolio tree-matroid optimization, thinned-Cox / MCMC diagnostic kernels, optional adaptive sequential POMDP VOI, and optional USGS three-part N0 endowment simulations only (no unreleased MNPI). Supplies no resource/reserve classification or execution authorization (INV-002).";

/// Parsed CLI options for `fmine explore portfolio` (`BD-9VSU`, `NB-23.4`, `BD-235`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExploreOptions {
    pub input: SliceInput,
    pub sequential_voi: bool,
    pub three_part: bool,
}

pub(super) fn parse(words: &[String]) -> Result<ExploreOptions, String> {
    let err = || format!("expected 'fmine {USAGE}'");
    if words.first().map(String::as_str) != Some("explore")
        || words.get(1).map(String::as_str) != Some("portfolio")
    {
        return Err(err());
    }
    let mut input: Option<SliceInput> = None;
    let mut sequential_voi = false;
    let mut three_part = false;
    let mut i = 2usize;
    while i < words.len() {
        match words[i].as_str() {
            "--synthetic" => {
                if input.is_some() {
                    return Err(err());
                }
                input = Some(SliceInput::Synthetic);
                i += 1;
            }
            "--input" => {
                if input.is_some() {
                    return Err(err());
                }
                let path = words.get(i + 1).ok_or_else(err)?;
                if path.trim().is_empty() || path.starts_with("--") {
                    return Err(err());
                }
                input = Some(SliceInput::Worksheet(PathBuf::from(path)));
                i += 2;
            }
            "--sequential-voi" => {
                if sequential_voi {
                    return Err(err());
                }
                sequential_voi = true;
                i += 1;
            }
            "--three-part" => {
                if three_part {
                    return Err(err());
                }
                three_part = true;
                i += 1;
            }
            _ => return Err(err()),
        }
    }
    let input = input.ok_or_else(err)?;
    Ok(ExploreOptions {
        input,
        sequential_voi,
        three_part,
    })
}

fn feed_class_str(f: OreFeedClass) -> &'static str {
    match f {
        OreFeedClass::OxideCil => "oxide_cil",
        OreFeedClass::SingleRefractoryRoasterOrAutoclave => "single_refractory",
        OreFeedClass::DoubleRefractoryRoasterOnly => "double_refractory",
    }
}

struct ExploreParams {
    budget_usd_m: f64,
    roaster_binding: bool,
    oxide_usd_per_oz: f64,
    single_refractory_usd_per_oz: f64,
    double_refractory_usd_per_oz: f64,
    hazard_intensity: f64,
    seed_root: u64,
    submodularity_spot_checks: usize,
}

fn synthetic_params() -> ExploreParams {
    ExploreParams {
        budget_usd_m: 18.0,
        roaster_binding: true,
        oxide_usd_per_oz: 620.0,
        single_refractory_usd_per_oz: 560.0,
        double_refractory_usd_per_oz: 310.0,
        hazard_intensity: 0.42,
        seed_root: 0x5052_4F53_5045_4354,
        submodularity_spot_checks: 64,
    }
}

fn parse_worksheet(doc: &TomlDoc) -> Result<ExploreParams, Refusal> {
    let checks = usize::try_from(top_req_u64(doc, "submodularity_spot_checks")?)
        .map_err(|_| invalid_input("submodularity_spot_checks overflows usize"))?;
    if checks > 512 {
        return Err(invalid_input(
            "submodularity_spot_checks must be <= 512 for interactive CLI slices",
        ));
    }
    Ok(ExploreParams {
        budget_usd_m: top_req_f64(doc, "budget_usd_m")?,
        roaster_binding: top_req_bool(doc, "roaster_binding")?,
        oxide_usd_per_oz: top_req_f64(doc, "oxide_usd_per_oz")?,
        single_refractory_usd_per_oz: top_req_f64(doc, "single_refractory_usd_per_oz")?,
        double_refractory_usd_per_oz: top_req_f64(doc, "double_refractory_usd_per_oz")?,
        hazard_intensity: top_opt_f64(doc, "hazard_intensity")?.unwrap_or(0.42),
        seed_root: top_req_u64(doc, "seed_root")?,
        submodularity_spot_checks: checks,
    })
}

/// Conjugate Poisson-Gamma exploration discovery log-hazard posterior (`z = ln(lambda)`),
/// sampled directly by `fmine_infer::nuts::sample_nuts` (reverse-mode-free exact analytic gradient
/// using bitwise-portable `fmine_core::det::exp`).
///
/// Prior `lambda ~ Gamma(alpha0, beta0)` with mean `hazard_intensity`; likelihood
/// `hits ~ Poisson(effort * lambda)` gives exact posterior `Gamma(alpha, beta)` with
/// `log p(z) = alpha * z - beta * exp(z) + const` (including Jacobian `+z`).
struct PoissonGammaLogHazard {
    alpha: f64,
    beta: f64,
}

impl LogDensity for PoissonGammaLogHazard {
    fn dim(&self) -> usize {
        1
    }

    fn param_names(&self) -> Vec<String> {
        vec!["log_hazard".to_string()]
    }

    fn log_density_and_grad(
        &self,
        z: &[Qty<Scalar>],
    ) -> Result<(Qty<Scalar>, Vec<Qty<Scalar>>), Refusal> {
        let x = match z.first().map(|v| v.value()) {
            Some(v) if v.is_finite() => v,
            _ => {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    "log_hazard must be a finite 1D coordinate",
                ));
            }
        };
        if x > 50.0 {
            return Ok((
                Qty::new(f64::NEG_INFINITY),
                vec![Qty::new(f64::NEG_INFINITY)],
            ));
        }
        let lam = exp(x);
        let lp = self.alpha * x - self.beta * lam;
        let grad = self.alpha - self.beta * lam;
        Ok((Qty::new(lp), vec![Qty::new(grad)]))
    }
}

fn run_cox_sequential_voi(params: &ExploreParams) -> Result<SequentialVoiCertificate, Refusal> {
    // 1. Fit a certified 3x2 SPDE-Cox Laplace posterior spanning A0, A2, A3, and A4 cells.
    let mesh = RegularMesh2D::new(
        CrsId::NGM_UTM11N,
        Real::new(Qty::new(500_000.0)),
        Real::new(Qty::new(4_500_000.0)),
        3,
        2,
        Real::new(Qty::new(1_000.0)),
        Real::new(Qty::new(1_000.0)),
    )?;
    let spde = SpdeParams::new(Real::new(Qty::new(2_500.0)), Real::new(Qty::new(0.75)))?;
    let prior = MineralSystemsPrior::constant(Real::new(Qty::new(-14.2)))?;
    let h = params.hazard_intensity;
    let observations = vec![
        NodeObservation {
            cumulative_hazard: Qty::new(0.0),
            coverage: CoverageConfidence::High,
            manski_era_pi_max: Qty::new(0.0),
            observed_deposits: 0,
        },
        NodeObservation {
            cumulative_hazard: Qty::new(h),
            coverage: CoverageConfidence::High,
            manski_era_pi_max: Qty::new(0.0),
            observed_deposits: 0,
        },
        NodeObservation {
            cumulative_hazard: Qty::new(h * 1.5),
            coverage: CoverageConfidence::High,
            manski_era_pi_max: Qty::new(0.0),
            observed_deposits: 1,
        },
        NodeObservation {
            cumulative_hazard: Qty::new(h * 0.4),
            coverage: CoverageConfidence::Unknown,
            manski_era_pi_max: Qty::new(0.50),
            observed_deposits: 0,
        },
        NodeObservation {
            cumulative_hazard: Qty::new(0.0),
            coverage: CoverageConfidence::Medium,
            manski_era_pi_max: Qty::new(0.0),
            observed_deposits: 0,
        },
        NodeObservation {
            cumulative_hazard: Qty::new(h * 0.8),
            coverage: CoverageConfidence::High,
            manski_era_pi_max: Qty::new(0.0),
            observed_deposits: 0,
        },
    ];
    let cox_model = ThinnedCoxModel {
        mesh,
        spde,
        prior,
        observations,
    };
    let fit = fit_cox_laplace(&cox_model, &LaplaceConfig::default())?;
    // 2. Export Layer-K1 SpatialIntensityGrid (E -> K1, zero E -> E coupling).
    let grid = fit.to_posterior_grid("LODESTAR-SPDE-3X2", GridSearchMode::CoxRegional)?;

    // 3. Couple K1 SpatialIntensityGrid directly into adaptive sequential POMDP VOI.
    let value_scale = (params.single_refractory_usd_per_oz / 500.0).max(0.2);
    let targets = vec![
        TargetEconomicSpec {
            target_id: "cell-0-0".to_string(),
            net_value_if_discovered_usd_m: Qty::new(110.0 * value_scale),
            development_option_cost_usd_m: Qty::new(0.0),
        },
        TargetEconomicSpec {
            target_id: "cell-1-0".to_string(),
            net_value_if_discovered_usd_m: Qty::new(95.0 * value_scale),
            development_option_cost_usd_m: Qty::new(0.0),
        },
        TargetEconomicSpec {
            target_id: "cell-2-0".to_string(),
            net_value_if_discovered_usd_m: Qty::new(140.0 * value_scale),
            development_option_cost_usd_m: Qty::new(0.0),
        },
        TargetEconomicSpec {
            target_id: "cell-0-1".to_string(),
            net_value_if_discovered_usd_m: Qty::new(125.0 * value_scale),
            development_option_cost_usd_m: Qty::new(0.0),
        },
        TargetEconomicSpec {
            target_id: "cell-1-1".to_string(),
            net_value_if_discovered_usd_m: Qty::new(165.0 * value_scale),
            development_option_cost_usd_m: Qty::new(0.0),
        },
    ];
    let candidates = vec![
        SequentialHoleCandidate {
            hole_id: "COL-NORTH-01".to_string(),
            pad_id: "PAD-NORTH".to_string(),
            parent_id: String::new(),
            is_wedge: false,
            target_id: "cell-0-0".to_string(),
            detection_prob: Qty::new(0.55),
            drill_cost_usd_m: Qty::new(2.2),
            pad_setup_cost_usd_m: Qty::new(0.8),
            parent_setup_cost_usd_m: Qty::new(0.4),
        },
        SequentialHoleCandidate {
            hole_id: "WDG-NORTH-01A".to_string(),
            pad_id: "PAD-NORTH".to_string(),
            parent_id: "COL-NORTH-01".to_string(),
            is_wedge: true,
            target_id: "cell-1-1".to_string(),
            detection_prob: Qty::new(0.62),
            drill_cost_usd_m: Qty::new(1.1),
            pad_setup_cost_usd_m: Qty::new(0.0),
            parent_setup_cost_usd_m: Qty::new(0.0),
        },
        SequentialHoleCandidate {
            hole_id: "COL-EAST-01".to_string(),
            pad_id: "PAD-EAST".to_string(),
            parent_id: String::new(),
            is_wedge: false,
            target_id: "cell-2-0".to_string(),
            detection_prob: Qty::new(0.58),
            drill_cost_usd_m: Qty::new(2.4),
            pad_setup_cost_usd_m: Qty::new(0.7),
            parent_setup_cost_usd_m: Qty::new(0.4),
        },
        SequentialHoleCandidate {
            hole_id: "COL-WEST-A4".to_string(),
            pad_id: "PAD-WEST".to_string(),
            parent_id: String::new(),
            is_wedge: false,
            target_id: "cell-0-1".to_string(),
            detection_prob: Qty::new(0.50),
            drill_cost_usd_m: Qty::new(2.0),
            pad_setup_cost_usd_m: Qty::new(0.6),
            parent_setup_cost_usd_m: Qty::new(0.3),
        },
    ];
    let prob = SequentialVoiProblem {
        grid,
        targets,
        candidates,
        constraints: SequentialMatroidConstraints {
            budget_usd_m: Qty::new(params.budget_usd_m),
            max_holes: 3,
            max_per_pad: BTreeMap::from([("PAD-NORTH".to_string(), 2)]),
            max_wedges_per_parent: 2,
        },
        uu_allowance: Some(UnknownUnknownAllowance {
            allowance_id: "UU-LODESTAR-PUBLIC-V1".to_string(),
            uu_penalty_usd_m: Qty::new(1.5),
            uu_detection_haircut: Qty::new(0.05),
        }),
    };
    let cfg = SequentialVoiConfig {
        rollout_horizon: 2,
        crn_mc_samples: 512,
        seed_root: params.seed_root,
    };
    optimize_sequential_voi_pomdp(&prob, &cfg)
}

fn format_sequential_voi_json(cert: &SequentialVoiCertificate) -> String {
    let rec = cert
        .recommended_first_hole_id
        .as_deref()
        .map_or_else(|| "null".to_string(), js);
    let run = cert
        .runner_up_first_hole_id
        .as_deref()
        .map_or_else(|| "null".to_string(), js);
    let steps = cert
        .selected_steps
        .iter()
        .map(|s| {
            format!(
                "{{\"step_index\":{},\"hole_id\":{},\"pad_id\":{},\"target_id\":{},\"is_wedge\":{},\"absence_class\":{},\"incremental_cost_usd_m\":{},\"marginal_evsi_usd_m\":{},\"cumulative_evsi_usd_m\":{}}}",
                s.step_index,
                js(&s.hole_id),
                js(&s.pad_id),
                js(&s.target_id),
                s.is_wedge,
                js(s.target_absence_class.as_str()),
                fmt_f64(s.incremental_cost_usd_m.value()),
                fmt_f64(s.marginal_evsi_usd_m.value()),
                fmt_f64(s.cumulative_evsi_usd_m.value()),
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"grid_id\":{},\"synthetic_fixture\":true,\"search_mode\":{},\"rollout_horizon\":{},\"recommended_first_hole_id\":{rec},\"runner_up_first_hole_id\":{run},\"celf_expected_voi_usd_m\":{},\"myopic_expected_voi_usd_m\":{},\"adaptive_pomdp_voi_usd_m\":{},\"mc_expected_voi_usd_m\":{},\"mc_std_error_usd_m\":{},\"total_cost_usd_m\":{},\"celf_marginal_evals\":{},\"naive_greedy_marginal_evals\":{},\"submodular_curvature\":{},\"nemhauser_wolsey_ratio\":{},\"certified_approximation_ratio\":{},\"online_submodular_upper_bound_usd_m\":{},\"manski_voi_lower_usd_m\":{},\"manski_voi_upper_usd_m\":{},\"uu_allowance_id\":{},\"uu_flip_margin_usd_m\":{},\"decision_flips_under_uu\":{},\"calibration_status\":{},\"reserve_disclosure_claim\":{},\"execution_authorized\":{},\"geotechnical_signoff\":{},\"regulatory_compliance_claim\":{},\"source_grid_digest\":{},\"certificate_digest\":{},\"selected_steps\":[{steps}]}}",
        js(&cert.grid_id),
        js(cert.search_mode.as_str()),
        cert.rollout_horizon,
        fmt_f64(cert.celf_expected_voi_usd_m.value()),
        fmt_f64(cert.myopic_expected_voi_usd_m.value()),
        fmt_f64(cert.adaptive_pomdp_voi_usd_m.value()),
        fmt_f64(cert.mc_expected_voi_usd_m.value()),
        fmt_f64(cert.mc_std_error_usd_m.value()),
        fmt_f64(cert.total_cost_usd_m.value()),
        cert.celf_marginal_evals,
        cert.naive_greedy_marginal_evals,
        fmt_f64(cert.submodular_curvature.value()),
        fmt_f64(cert.nemhauser_wolsey_ratio.value()),
        fmt_f64(cert.certified_approximation_ratio.value()),
        fmt_f64(cert.online_submodular_upper_bound_usd_m.value()),
        fmt_f64(cert.manski_voi_lower_usd_m.value()),
        fmt_f64(cert.manski_voi_upper_usd_m.value()),
        js(&cert.uu_allowance_id),
        fmt_f64(cert.uu_flip_margin_usd_m.value()),
        cert.decision_flips_under_uu,
        js(cert.calibration_status),
        cert.reserve_disclosure_claim,
        cert.execution_authorized,
        cert.geotechnical_signoff,
        cert.regulatory_compliance_claim,
        js(&cert.source_grid_digest.to_string()),
        js(&cert.certificate_digest.to_string()),
    )
}

fn run_synthetic_three_part(
    seed_root: u64,
) -> Result<(ThreePartEndowmentSummary, ExactQty), Refusal> {
    let err = |e: fmine_explore::ExploreError| {
        Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("explore three-part: {e}"),
        )
    };
    let q = |n: i128, d: i128| -> Result<ExactQty, Refusal> {
        ExactQty::new(n, d).map_err(|e| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("explore three-part exact ratio: {e}"),
            )
        })
    };
    let pmf = UndiscoveredCountPmf::from_usgs_mark3b_quantiles(1, 3, 6).map_err(err)?;
    let gt_model = vec![
        GradeTonnageDeposit {
            deposit_id: "SYN-PORPH-01".to_string(),
            tonnage_kt: ExactQty::from_integer(120_000),
            grade_fraction: q(5, 1000)?,
        },
        GradeTonnageDeposit {
            deposit_id: "SYN-PORPH-02".to_string(),
            tonnage_kt: ExactQty::from_integer(250_000),
            grade_fraction: q(6, 1000)?,
        },
        GradeTonnageDeposit {
            deposit_id: "SYN-PORPH-03".to_string(),
            tonnage_kt: ExactQty::from_integer(400_000),
            grade_fraction: q(4, 1000)?,
        },
        GradeTonnageDeposit {
            deposit_id: "SYN-PORPH-04".to_string(),
            tonnage_kt: ExactQty::from_integer(180_000),
            grade_fraction: q(7, 1000)?,
        },
    ];
    let key1 = RngKey {
        seed_root,
        partition: 235,
        domain: 1,
        var_group: 1,
        realization: 0,
        brick: 0,
    };
    let key2 = RngKey {
        realization: 1,
        ..key1
    };
    let s1 = simulate_three_part_endowment("SYN-TRACT-N0-01", &pmf, &gt_model, 4_000, key1)
        .map_err(err)?;
    let s2 = simulate_three_part_endowment("SYN-TRACT-N0-01", &pmf, &gt_model, 4_000, key2)
        .map_err(err)?;
    let ks =
        ks_two_sample_exact(&s1.sorted_metal_draws_kt, &s2.sorted_metal_draws_kt).map_err(err)?;
    Ok((s1, ks))
}

fn format_three_part_json(s: &ThreePartEndowmentSummary, ks: ExactQty) -> String {
    let ratio = |v: ExactQty| format!("{}/{}", v.num(), v.den());
    format!(
        "{{\"tract_id\":{},\"synthetic_fixture\":true,\"evidence_class\":\"modelled_uncalibrated\",\"calibrated\":false,\"n_draws\":{},\"p10_metal_kt\":{},\"p50_metal_kt\":{},\"p90_metal_kt\":{},\"empirical_mean_metal_kt\":{},\"analytical_mean_metal_kt\":{},\"empirical_zero_fraction\":{},\"replicate_ks_distance\":{},\"p50_metal_kt_exact\":{},\"analytical_mean_metal_kt_exact\":{},\"replicate_ks_exact\":{},\"reserve_disclosure_claim\":false,\"execution_authorized\":false,\"geotechnical_signoff\":false,\"regulatory_compliance_claim\":false}}",
        js(&s.tract_id),
        s.n_draws,
        fmt_f64(s.p10_metal_kt.to_f64()),
        fmt_f64(s.p50_metal_kt.to_f64()),
        fmt_f64(s.p90_metal_kt.to_f64()),
        fmt_f64(s.empirical_mean_metal_kt.to_f64()),
        fmt_f64(s.analytical_mean_metal_kt.to_f64()),
        fmt_f64(s.empirical_zero_fraction.to_f64()),
        fmt_f64(ks.to_f64()),
        js(&ratio(s.p50_metal_kt)),
        js(&ratio(s.analytical_mean_metal_kt)),
        js(&ratio(ks)),
    )
}

pub(super) fn execute(opts: &ExploreOptions, root: &Path) -> Envelope {
    match execute_inner(opts, root) {
        Ok(env) => env,
        Err(r) => {
            let mut env = Envelope::refused(VERB, r, default_next_actions());
            env.no_claim = Some(NO_CLAIM);
            env
        }
    }
}

fn execute_inner(opts: &ExploreOptions, root: &Path) -> Result<Envelope, Refusal> {
    if matches!(opts.input, SliceInput::Worksheet(_)) && (opts.sequential_voi || opts.three_part) {
        return Err(invalid_input(
            "explore portfolio --sequential-voi and --three-part require --synthetic (never silently substitute synthetic grids or tracts into a worksheet run)",
        ));
    }
    let (mode, source_json, params) = match &opts.input {
        SliceInput::Synthetic => ("synthetic", "null".to_string(), synthetic_params()),
        SliceInput::Worksheet(path) => {
            let (doc, src) = load_worksheet(root, path, "explore portfolio worksheet", SCHEMA)?;
            ("worksheet", src, parse_worksheet(&doc)?)
        }
    };

    let det_prob =
        detection_probability_from_hazard(Real::new(Qty::new(params.hazard_intensity)))?.value();
    if !params.hazard_intensity.is_finite() || params.hazard_intensity <= 0.0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "hazard_intensity must be finite and strictly positive, got {}",
                params.hazard_intensity
            ),
        ));
    }
    // Gamma(4, 4/h) prior updated with 6 hits over 6/h effort -> posterior Gamma(10, 10/h), E[lambda] = h.
    let alpha = 10.0;
    let beta = 10.0 / params.hazard_intensity;
    let model = PoissonGammaLogHazard { alpha, beta };
    let z0 = ln(params.hazard_intensity);
    let inits = [
        vec![Qty::new(z0 - 0.35)],
        vec![Qty::new(z0 - 0.10)],
        vec![Qty::new(z0 + 0.10)],
        vec![Qty::new(z0 + 0.35)],
    ];
    let nuts_cfg = NutsConfig {
        seed_root: params.seed_root,
        num_warmup: 400,
        num_draws: 800,
        ..NutsConfig::default()
    };
    let nuts_res = sample_nuts(&model, &inits, &nuts_cfg)?;
    let lambda_draws = nuts_res
        .chains
        .iter()
        .flat_map(|chain| chain.iter())
        .map(|draw| draw.first().map(|v| exp(v.value())))
        .collect::<Option<Vec<f64>>>()
        .ok_or_else(|| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "NUTS sampler returned an empty parameter vector",
            )
        })?;
    let n_total = lambda_draws.len().max(1) as f64;
    let post_mean_hazard: f64 = lambda_draws.iter().sum::<f64>() / n_total;
    let post_var_hazard: f64 = lambda_draws
        .iter()
        .map(|&v| {
            let d = v - post_mean_hazard;
            d * d
        })
        .sum::<f64>()
        / n_total;
    let post_sd_hazard = sqrt(post_var_hazard);
    let analytic_mean_hazard = alpha / beta;
    let post_det_prob =
        detection_probability_from_hazard(Real::new(Qty::new(post_mean_hazard)))?.value();
    let diag = &nuts_res.certificate;
    let diag_verdict = match &diag.verdict {
        DiagnosticVerdict::Certified => "certified",
        DiagnosticVerdict::Refused(_) => "refused",
    };

    let shadows = ProcessingShadowValues {
        roaster_binding: params.roaster_binding,
        oxide_value_per_oz_usd: Qty::new(params.oxide_usd_per_oz),
        single_refractory_value_per_oz_usd: Qty::new(params.single_refractory_usd_per_oz),
        double_refractory_value_per_oz_usd: Qty::new(params.double_refractory_usd_per_oz),
    };
    let problem = build_fourmile_problem(shadows, false)?;
    let cfg = PortfolioOptimizerConfig {
        seed_root: params.seed_root,
        submodularity_spot_checks: params.submodularity_spot_checks,
    };
    let cert = optimize_drill_portfolio(&problem, UsdM(Qty::new(params.budget_usd_m)), &cfg)?;
    let split = evaluate_fourmile_refractory_split(
        UsdM(Qty::new(params.budget_usd_m)),
        UsdPerOz(Qty::new(params.oxide_usd_per_oz)),
        UsdPerOz(Qty::new(params.single_refractory_usd_per_oz)),
        UsdPerOz(Qty::new(params.double_refractory_usd_per_oz)),
        &cfg,
    )?;

    let anchors = fourmile_intercept_anchors();
    let anchors_json = anchors
        .iter()
        .map(|a| {
            format!(
                "{{\"hole_id\":{},\"evidence_id\":{},\"zone_label\":{},\"ore_feed\":{},\"interval_m\":{},\"grade_g_per_t\":{},\"is_directional_daughter\":{}}}",
                js(a.hole_id),
                js(a.evidence_id),
                js(a.zone_label),
                js(feed_class_str(a.ore_feed)),
                fmt_f64(a.interval_m.value()),
                fmt_f64(a.grade_g_per_t.value()),
                a.is_directional_daughter,
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let by_feed_json = cert
        .expected_value_by_feed
        .iter()
        .map(|(&k, &v)| format!("{}:{}", js(feed_class_str(k)), fmt_f64(v.value())))
        .collect::<Vec<_>>()
        .join(",");
    let diag_param = diag.parameters.first();
    let (split_rhat, bulk_ess, tail_ess) = match diag_param {
        Some(p) => (
            p.split_rhat
                .map_or_else(|| "null".to_string(), |v| fmt_f64(v.value())),
            fmt_f64(p.bulk_ess.value()),
            fmt_f64(p.tail_ess.value()),
        ),
        None => ("null".to_string(), "null".to_string(), "null".to_string()),
    };
    let cert_hex = cert.certificate_digest.to_string();
    let seq_voi_cert = if opts.sequential_voi {
        Some(run_cox_sequential_voi(&params)?)
    } else {
        None
    };
    let seq_voi_json = seq_voi_cert
        .as_ref()
        .map_or_else(|| "null".to_string(), format_sequential_voi_json);
    let three_part_res = if opts.three_part {
        Some(run_synthetic_three_part(params.seed_root)?)
    } else {
        None
    };
    let three_part_json = three_part_res.as_ref().map_or_else(
        || "null".to_string(),
        |(s, ks)| format_three_part_json(s, *ks),
    );

    let payload = format!(
        "{{\"schema\":{},\"mode\":{},\"evaluation_basis\":\"public\",\"source\":{source_json},\"infer_kernel\":{{\"sampler\":\"hmc_nuts_poisson_gamma\",\"hazard_intensity\":{},\"analytic_mean_hazard\":{},\"posterior_mean_hazard\":{},\"posterior_sd_hazard\":{},\"detection_probability\":{},\"posterior_detection_probability\":{},\"num_chains\":{},\"draws_per_chain\":{},\"total_divergences\":{},\"verdict\":{},\"split_rhat\":{split_rhat},\"bulk_ess\":{bulk_ess},\"tail_ess\":{tail_ess}}},\"portfolio\":{{\"budget_usd_m\":{},\"total_cost_usd_m\":{},\"expected_value_usd_m\":{},\"upper_bound_usd_m\":{},\"optimality_gap_usd_m\":{},\"optimality_gap_ratio\":{},\"lagrangian_dual_lambda\":{},\"submodularity_checks_run\":{},\"submodularity_verified\":{},\"activated_pad_count\":{},\"expected_value_by_feed\":{{{by_feed_json}}},\"certificate_digest\":{}}},\"refractory_split\":{{\"unconstrained_single_refractory_share\":{},\"binding_single_refractory_share\":{},\"portfolio_flipped_under_roaster_constraint\":{}}},\"sequential_voi\":{seq_voi_json},\"three_part\":{three_part_json},\"public_intercept_anchors\":[{anchors_json}]}}",
        js(SCHEMA),
        js(mode),
        fmt_f64(params.hazard_intensity),
        fmt_f64(analytic_mean_hazard),
        fmt_f64(post_mean_hazard),
        fmt_f64(post_sd_hazard),
        fmt_f64(det_prob),
        fmt_f64(post_det_prob),
        diag.num_chains,
        diag.draws_per_chain,
        diag.total_divergences,
        js(diag_verdict),
        fmt_f64(cert.budget_usd_m.value()),
        fmt_f64(cert.total_cost_usd_m.value()),
        fmt_f64(cert.expected_value_usd_m.value()),
        fmt_f64(cert.upper_bound_usd_m.value()),
        fmt_f64(cert.optimality_gap_usd_m.value()),
        fmt_f64(cert.optimality_gap_ratio.value()),
        fmt_f64(cert.lagrangian_dual_lambda.value()),
        cert.submodularity_checks_run,
        cert.submodularity_verified,
        cert.activation_tree.len(),
        js(&cert_hex),
        fmt_f64(split.unconstrained_single_refractory_share.value()),
        fmt_f64(split.binding_single_refractory_share.value()),
        split.portfolio_flipped_under_roaster_constraint,
    );
    let seq_md = seq_voi_cert.as_ref().map_or_else(String::new, |sv| {
        format!(
            "- Sequential POMDP VOI (horizon `{}`): adaptive `${}M` vs myopic `${}M` | first hole `{}` | certified ratio `{}` (`1-1/e` floor `{}`) | UU flip margin `${}M` (`uncalibrated`)\n",
            sv.rollout_horizon,
            fmt_f64(sv.adaptive_pomdp_voi_usd_m.value()),
            fmt_f64(sv.myopic_expected_voi_usd_m.value()),
            sv.recommended_first_hole_id.as_deref().unwrap_or("none"),
            fmt_f64(sv.certified_approximation_ratio.value()),
            fmt_f64(sv.nemhauser_wolsey_ratio.value()),
            fmt_f64(sv.uu_flip_margin_usd_m.value()),
        )
    });
    let tp_md = three_part_res.as_ref().map_or_else(String::new, |(s, ks)| {
        format!(
            "- USGS Three-Part N0 (`{}`): `n = {}` draws | p10/p50/p90 `{}` / `{}` / `{}` kt | mean `{}` vs Wald `{}` kt | replicate KS `{}`\n",
            s.tract_id,
            s.n_draws,
            fmt_f64(s.p10_metal_kt.to_f64()),
            fmt_f64(s.p50_metal_kt.to_f64()),
            fmt_f64(s.p90_metal_kt.to_f64()),
            fmt_f64(s.empirical_mean_metal_kt.to_f64()),
            fmt_f64(s.analytical_mean_metal_kt.to_f64()),
            fmt_f64(ks.to_f64()),
        )
    });
    let md = format!(
        "# Lodestar Exploration Portfolio (Public Basis)\n\n- Mode: `{mode}` | Budget: `${}M` | Total cost: `${}M`\n- Expected value: `${}M` (dual upper bound `${}M`, gap `{}`)\n- Submodularity verified: `{}` (`{}` checks)\n- Cox detection probability (`h = {}`): `{}` | MCMC verdict: `{diag_verdict}`\n- Roaster split flipped portfolio: `{}`\n{seq_md}{tp_md}- Certificate digest: `{cert_hex}`\n\n{NO_CLAIM}\n",
        fmt_f64(cert.budget_usd_m.value()),
        fmt_f64(cert.total_cost_usd_m.value()),
        fmt_f64(cert.expected_value_usd_m.value()),
        fmt_f64(cert.upper_bound_usd_m.value()),
        fmt_f64(cert.optimality_gap_ratio.value()),
        cert.submodularity_verified,
        cert.submodularity_checks_run,
        fmt_f64(params.hazard_intensity),
        fmt_f64(det_prob),
        split.portfolio_flipped_under_roaster_constraint,
    );
    let mut env = Envelope::ok(VERB, payload, default_next_actions());
    env.certificate = Some(cert_hex);
    env.no_claim = Some(NO_CLAIM);
    env.rendered_markdown = Some(md);
    Ok(env)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explore_portfolio_parses_and_executes_sequential_voi() {
        let words: Vec<String> = ["explore", "portfolio", "--synthetic", "--sequential-voi"]
            .into_iter()
            .map(String::from)
            .collect();
        let opts = parse(&words).expect("parse --sequential-voi");
        assert!(opts.sequential_voi);
        let env = execute(&opts, Path::new("."));
        assert_eq!(env.status, "ok");
        assert!(env.payload_json.contains("\"sequential_voi\":{"));
        assert!(
            env.payload_json
                .contains("\"search_mode\":\"cox_regional\"")
        );
        assert!(env.payload_json.contains("\"nemhauser_wolsey_ratio\":"));
        assert!(
            env.payload_json
                .contains("\"calibration_status\":\"uncalibrated\"")
        );
        assert!(
            env.payload_json
                .contains("\"reserve_disclosure_claim\":false")
        );
        assert!(env.payload_json.contains("\"execution_authorized\":false"));

        // Re-running without --sequential-voi emits null while keeping ok status.
        let base_words: Vec<String> = ["explore", "portfolio", "--synthetic"]
            .into_iter()
            .map(String::from)
            .collect();
        let base_opts = parse(&base_words).expect("parse base");
        assert!(!base_opts.sequential_voi);
        let base_env = execute(&base_opts, Path::new("."));
        assert_eq!(base_env.status, "ok");
        assert!(base_env.payload_json.contains("\"sequential_voi\":null"));
        assert!(env.payload_json.contains("\"synthetic_fixture\":true"));

        // Worksheet + --sequential-voi / --three-part must refuse fail-closed rather than substituting synthetic inputs.
        for flag in ["--sequential-voi", "--three-part"] {
            let ws_words: Vec<String> = ["explore", "portfolio", "--input", "site_exp.toml", flag]
                .into_iter()
                .map(String::from)
                .collect();
            let ws_opts = parse(&ws_words).expect("parse worksheet + synthetic-only flag");
            let ws_env = execute(&ws_opts, Path::new("."));
            assert_eq!(ws_env.status, "refused");
            assert_eq!(
                ws_env.refusal.as_ref().map(|r| r.code),
                Some("FMINE-REF-105")
            );
            assert_eq!(ws_env.no_claim, Some(NO_CLAIM));
        }

        // Synthetic --three-part replays deterministically with exact rational ratios and INV-002 false.
        let tp_words: Vec<String> = ["explore", "portfolio", "--synthetic", "--three-part"]
            .into_iter()
            .map(String::from)
            .collect();
        let tp_opts = parse(&tp_words).expect("parse --three-part");
        assert!(tp_opts.three_part && !tp_opts.sequential_voi);
        let tp1 = execute(&tp_opts, Path::new("."));
        let tp2 = execute(&tp_opts, Path::new("."));
        assert_eq!(tp1.status, "ok");
        assert_eq!(tp1.payload_json, tp2.payload_json);
        assert!(
            tp1.payload_json
                .contains("\"tract_id\":\"SYN-TRACT-N0-01\"")
        );
        assert!(
            tp1.payload_json
                .contains("\"analytical_mean_metal_kt_exact\":")
        );
        assert!(tp1.payload_json.contains("\"replicate_ks_distance\":"));
        assert!(
            tp1.payload_json
                .contains("\"reserve_disclosure_claim\":false")
        );
    }
}
