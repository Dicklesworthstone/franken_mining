//! Lodestar Bayesian chain certification (`fmine-infer`) and tree-matroid drill-portfolio
//! optimization (`fmine-prospect`) read-only CLI slice (`BD-9VSU` / `NB-12`).
//! Determinism: BitwisePortable
//!
//! Public-lane & no-claim boundary (`INV-002`, `INV-007`): runs strictly in public-basis mode
//! (`include_unreleased_mnpi_shift = false`, `FMINE-REF-301` wall respected). Supplies no mineral
//! resource/reserve classification, investment advice, or drilling execution authorization.

use std::path::Path;

use fmine_core::det::cos;
use fmine_evidence::Refusal;
use fmine_infer::ad::Real;
use fmine_infer::cox::detection_probability_from_hazard;
use fmine_infer::diagnostics::{
    ChainRuntimeStats, DiagnosticThresholds, DiagnosticVerdict, certify_chains,
};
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

/// Deterministic well-mixed 4-chain pseudo-posterior draws to exercise `fmine_infer::certify_chains`
/// (rank-normalized split-R-hat, bulk/tail ESS, and E-BFMI).
fn build_reference_chains(hazard: f64) -> (Vec<Vec<Vec<f64>>>, Vec<ChainRuntimeStats>) {
    let n_chains = 4usize;
    let n_draws = 160usize;
    let mut chains = Vec::with_capacity(n_chains);
    let mut stats = Vec::with_capacity(n_chains);
    for c in 0..n_chains {
        let mut draws = Vec::with_capacity(n_draws);
        let mut energies = Vec::with_capacity(n_draws);
        let phase = (c as f64) * std::f64::consts::FRAC_PI_2;
        for d in 0..n_draws {
            let t = (d as f64) * 2.399_963_229_728_653 + phase;
            let u = cos(t) + 0.35 * cos(t * std::f64::consts::E);
            draws.push(vec![hazard + 0.04 * u]);
            energies.push(1.2 + 0.9 * cos(t * 1.732_05 + (c as f64) * 0.4));
        }
        chains.push(draws);
        stats.push(ChainRuntimeStats {
            chain_id: c,
            adapted_step_size: 0.18,
            post_warmup_divergences: 0,
            max_treedepth_hits: 0,
            mean_accept_prob: 0.82,
            post_warmup_energies: energies,
        });
    }
    (chains, stats)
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
    let (chains, chain_stats) = build_reference_chains(params.hazard_intensity);
    let diag = match certify_chains(
        &chains,
        &["log_hazard_proxy".to_string()],
        &chain_stats,
        &DiagnosticThresholds::default(),
    ) {
        Ok(d) => d,
        Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
    };
    let diag_verdict = match &diag.verdict {
        DiagnosticVerdict::Certified => "certified",
        DiagnosticVerdict::Refused(_) => "refused",
    };

    let shadows = ProcessingShadowValues {
        roaster_binding: params.roaster_binding,
        oxide_value_per_oz_usd: params.oxide_usd_per_oz,
        single_refractory_value_per_oz_usd: params.single_refractory_usd_per_oz,
        double_refractory_value_per_oz_usd: params.double_refractory_usd_per_oz,
    };
    let problem = match build_fourmile_problem(shadows, false) {
        Ok(p) => p,
        Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
    };
    let cfg = PortfolioOptimizerConfig {
        seed_root: params.seed_root,
        submodularity_spot_checks: params.submodularity_spot_checks,
    };
    let cert = match optimize_drill_portfolio(&problem, UsdM(params.budget_usd_m), &cfg) {
        Ok(c) => c,
        Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
    };
    let split = match evaluate_fourmile_refractory_split(
        UsdM(params.budget_usd_m),
        UsdPerOz(params.oxide_usd_per_oz),
        UsdPerOz(params.single_refractory_usd_per_oz),
        UsdPerOz(params.double_refractory_usd_per_oz),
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
                fmt_f64(a.interval_m),
                fmt_f64(a.grade_g_per_t),
                a.is_directional_daughter,
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let by_feed_json = cert
        .expected_value_by_feed
        .iter()
        .map(|(&k, &v)| format!("{}:{}", js(feed_class_str(k)), fmt_f64(v)))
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
        "{{\"schema\":{},\"mode\":{},\"evaluation_basis\":\"public\",\"source\":{source_json},\"infer_kernel\":{{\"hazard_intensity\":{},\"detection_probability\":{},\"num_chains\":{},\"draws_per_chain\":{},\"verdict\":{},\"split_rhat\":{split_rhat},\"bulk_ess\":{bulk_ess},\"tail_ess\":{tail_ess}}},\"portfolio\":{{\"budget_usd_m\":{},\"total_cost_usd_m\":{},\"expected_value_usd_m\":{},\"upper_bound_usd_m\":{},\"optimality_gap_usd_m\":{},\"optimality_gap_ratio\":{},\"lagrangian_dual_lambda\":{},\"submodularity_checks_run\":{},\"submodularity_verified\":{},\"activated_pad_count\":{},\"expected_value_by_feed\":{{{by_feed_json}}},\"certificate_digest\":{}}},\"refractory_split\":{{\"unconstrained_single_refractory_share\":{},\"binding_single_refractory_share\":{},\"portfolio_flipped_under_roaster_constraint\":{}}},\"public_intercept_anchors\":[{anchors_json}]}}",
        js(SCHEMA),
        js(mode),
        fmt_f64(params.hazard_intensity),
        fmt_f64(det_prob),
        diag.num_chains,
        diag.draws_per_chain,
        js(diag_verdict),
        fmt_f64(cert.budget_usd_m),
        fmt_f64(cert.total_cost_usd_m),
        fmt_f64(cert.expected_value_usd_m),
        fmt_f64(cert.upper_bound_usd_m),
        fmt_f64(cert.optimality_gap_usd_m),
        fmt_f64(cert.optimality_gap_ratio),
        fmt_f64(cert.lagrangian_dual_lambda),
        cert.submodularity_checks_run,
        cert.submodularity_verified,
        cert.activation_tree.len(),
        js(&cert_hex),
        fmt_f64(split.unconstrained_single_refractory_share),
        fmt_f64(split.binding_single_refractory_share),
        split.portfolio_flipped_under_roaster_constraint,
    );
    let md = format!(
        "# Lodestar Exploration Portfolio (Public Basis)\n\n- Mode: `{mode}` | Budget: `${}M` | Total cost: `${}M`\n- Expected value: `${}M` (dual upper bound `${}M`, gap `{}`)\n- Submodularity verified: `{}` (`{}` checks)\n- Cox detection probability (`h = {}`): `{}` | MCMC verdict: `{diag_verdict}`\n- Roaster split flipped portfolio: `{}`\n- Certificate digest: `{cert_hex}`\n\n{NO_CLAIM}\n",
        fmt_f64(cert.budget_usd_m),
        fmt_f64(cert.total_cost_usd_m),
        fmt_f64(cert.expected_value_usd_m),
        fmt_f64(cert.upper_bound_usd_m),
        fmt_f64(cert.optimality_gap_ratio),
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
