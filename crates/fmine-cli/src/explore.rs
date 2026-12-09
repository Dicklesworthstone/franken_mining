//! Lodestar Bayesian chain certification (`fmine-infer`) and tree-matroid drill-portfolio
//! optimization (`fmine-prospect`) read-only CLI slice (`BD-9VSU` / `NB-12`).
//! Determinism: BitwisePortable
//!
//! Public-lane & no-claim boundary (`INV-002`, `INV-007`): runs strictly in public-basis mode
//! (`include_unreleased_mnpi_shift = false`, `FMINE-REF-301` wall respected). Supplies no mineral
//! resource/reserve classification, investment advice, or drilling execution authorization.

use std::path::Path;

use fmine_core::det::{exp, ln, sqrt};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_infer::ad::{LogDensity, Real};
use fmine_infer::cox::detection_probability_from_hazard;
use fmine_infer::diagnostics::DiagnosticVerdict;
use fmine_infer::nuts::{NutsConfig, sample_nuts};
use fmine_prospect::fourmile::{
    build_fourmile_problem, evaluate_fourmile_refractory_split, fourmile_intercept_anchors,
};
use fmine_prospect::portfolio::{
    OreFeedClass, PortfolioOptimizerConfig, ProcessingShadowValues, optimize_drill_portfolio,
};
use fmine_prospect::{UsdM, UsdPerOz};
use fmine_registry::toml_subset::TomlDoc;

use crate::geotech::{
    SliceInput, default_next_actions, fmt_f64, invalid_input, load_worksheet, parse_slice_args,
    top_opt_f64, top_req_bool, top_req_f64, top_req_u64,
};
use crate::{Envelope, json_string as js};

pub(super) const VERB: &str = "explore portfolio";
pub(super) const USAGE: &str = "explore portfolio (--synthetic | --input <worksheet.toml>)";
pub(super) const SCHEMA: &str = "fmine.explore-portfolio.v1";

const NO_CLAIM: &str = "Evaluates public-basis Fourmile drill-portfolio tree-matroid optimization and thinned-Cox / MCMC diagnostic kernels only (no unreleased MNPI). Supplies no resource/reserve classification or execution authorization (INV-002).";

pub(super) fn parse(words: &[String]) -> Result<SliceInput, String> {
    parse_slice_args(words, "explore", "portfolio", USAGE)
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

    fn log_density_and_grad(&self, z: &[f64]) -> Result<(f64, Vec<f64>), Refusal> {
        let x = match z.first().copied() {
            Some(v) if v.is_finite() => v,
            _ => {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    "log_hazard must be a finite 1D coordinate",
                ));
            }
        };
        if x > 50.0 {
            return Ok((f64::NEG_INFINITY, vec![f64::NEG_INFINITY]));
        }
        let lam = exp(x);
        let lp = self.alpha * x - self.beta * lam;
        let grad = self.alpha - self.beta * lam;
        Ok((lp, vec![grad]))
    }
}

pub(super) fn execute(input: &SliceInput, root: &Path) -> Envelope {
    let (mode, source_json, params) = match input {
        SliceInput::Synthetic => ("synthetic", "null".to_string(), synthetic_params()),
        SliceInput::Worksheet(path) => {
            match load_worksheet(root, path, "explore portfolio worksheet", SCHEMA)
                .and_then(|(doc, src)| parse_worksheet(&doc).map(|p| (src, p)))
            {
                Ok((src, p)) => ("worksheet", src, p),
                Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
            }
        }
    };

    let det_prob = match detection_probability_from_hazard(Real(params.hazard_intensity)) {
        Ok(p) => p,
        Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
    };
    if !params.hazard_intensity.is_finite() || params.hazard_intensity <= 0.0 {
        return Envelope::refused(
            VERB,
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "hazard_intensity must be finite and strictly positive, got {}",
                    params.hazard_intensity
                ),
            ),
            default_next_actions(),
        );
    }
    // Gamma(4, 4/h) prior updated with 6 hits over 6/h effort -> posterior Gamma(10, 10/h), E[lambda] = h.
    let alpha = 10.0;
    let beta = 10.0 / params.hazard_intensity;
    let model = PoissonGammaLogHazard { alpha, beta };
    let z0 = ln(params.hazard_intensity);
    let inits = [
        vec![z0 - 0.35],
        vec![z0 - 0.10],
        vec![z0 + 0.10],
        vec![z0 + 0.35],
    ];
    let nuts_cfg = NutsConfig {
        seed_root: params.seed_root,
        num_warmup: 400,
        num_draws: 800,
        ..NutsConfig::default()
    };
    let nuts_res = match sample_nuts(&model, &inits, &nuts_cfg) {
        Ok(r) => r,
        Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
    };
    let Some(lambda_draws) = nuts_res
        .chains
        .iter()
        .flat_map(|chain| chain.iter())
        .map(|draw| draw.first().copied().map(exp))
        .collect::<Option<Vec<f64>>>()
    else {
        return Envelope::refused(
            VERB,
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "NUTS sampler returned an empty parameter vector",
            ),
            default_next_actions(),
        );
    };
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
    let post_det_prob = match detection_probability_from_hazard(Real(post_mean_hazard)) {
        Ok(p) => p,
        Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
    };
    let diag = &nuts_res.certificate;
    let diag_verdict = match &diag.verdict {
        DiagnosticVerdict::Certified => "certified",
        DiagnosticVerdict::Refused(_) => "refused",
    };

    let shadows = ProcessingShadowValues {
        roaster_binding: params.roaster_binding,
        oxide_value_per_oz_usd: fmine_units::Qty::new(params.oxide_usd_per_oz),
        single_refractory_value_per_oz_usd: fmine_units::Qty::new(
            params.single_refractory_usd_per_oz,
        ),
        double_refractory_value_per_oz_usd: fmine_units::Qty::new(
            params.double_refractory_usd_per_oz,
        ),
    };
    let problem = match build_fourmile_problem(shadows, false) {
        Ok(p) => p,
        Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
    };
    let cfg = PortfolioOptimizerConfig {
        seed_root: params.seed_root,
        submodularity_spot_checks: params.submodularity_spot_checks,
    };
    let cert = match optimize_drill_portfolio(
        &problem,
        UsdM(fmine_units::Qty::new(params.budget_usd_m)),
        &cfg,
    ) {
        Ok(c) => c,
        Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
    };
    let split = match evaluate_fourmile_refractory_split(
        UsdM(fmine_units::Qty::new(params.budget_usd_m)),
        UsdPerOz(fmine_units::Qty::new(params.oxide_usd_per_oz)),
        UsdPerOz(fmine_units::Qty::new(params.single_refractory_usd_per_oz)),
        UsdPerOz(fmine_units::Qty::new(params.double_refractory_usd_per_oz)),
        &cfg,
    ) {
        Ok(s) => s,
        Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
    };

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
            p.split_rhat.map_or_else(|| "null".to_string(), fmt_f64),
            fmt_f64(p.bulk_ess),
            fmt_f64(p.tail_ess),
        ),
        None => ("null".to_string(), "null".to_string(), "null".to_string()),
    };
    let cert_hex = cert.certificate_digest.to_string();

    let payload = format!(
        "{{\"schema\":{},\"mode\":{},\"evaluation_basis\":\"public\",\"source\":{source_json},\"infer_kernel\":{{\"sampler\":\"hmc_nuts_poisson_gamma\",\"hazard_intensity\":{},\"analytic_mean_hazard\":{},\"posterior_mean_hazard\":{},\"posterior_sd_hazard\":{},\"detection_probability\":{},\"posterior_detection_probability\":{},\"num_chains\":{},\"draws_per_chain\":{},\"total_divergences\":{},\"verdict\":{},\"split_rhat\":{split_rhat},\"bulk_ess\":{bulk_ess},\"tail_ess\":{tail_ess}}},\"portfolio\":{{\"budget_usd_m\":{},\"total_cost_usd_m\":{},\"expected_value_usd_m\":{},\"upper_bound_usd_m\":{},\"optimality_gap_usd_m\":{},\"optimality_gap_ratio\":{},\"lagrangian_dual_lambda\":{},\"submodularity_checks_run\":{},\"submodularity_verified\":{},\"activated_pad_count\":{},\"expected_value_by_feed\":{{{by_feed_json}}},\"certificate_digest\":{}}},\"refractory_split\":{{\"unconstrained_single_refractory_share\":{},\"binding_single_refractory_share\":{},\"portfolio_flipped_under_roaster_constraint\":{}}},\"public_intercept_anchors\":[{anchors_json}]}}",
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
    let md = format!(
        "# Lodestar Exploration Portfolio (Public Basis)\n\n- Mode: `{mode}` | Budget: `${}M` | Total cost: `${}M`\n- Expected value: `${}M` (dual upper bound `${}M`, gap `{}`)\n- Submodularity verified: `{}` (`{}` checks)\n- Cox detection probability (`h = {}`): `{}` | MCMC verdict: `{diag_verdict}`\n- Roaster split flipped portfolio: `{}`\n- Certificate digest: `{cert_hex}`\n\n{NO_CLAIM}\n",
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
    env
}
