//! DESIGN (`BD-162`, plan §20.9): Touchstone posterior reconciliation (`fmine recon run` on
//! `fmine.recon-posterior.v1`) and attested period close (`fmine recon close`), emitting canonical
//! `ReconciliationCertificate` (`RCRT`) + `FMT-CERT-1` certificates verified offline by
//! `fmine-verify` (FMT-CERT-1 and its inputs) and `recon run --replay-close` (full recomputation).
//! Determinism: DeterministicPerIsa (delegates WLS/bias/identifiability to `fmine-recon` with
//! canonical ordering and SHA-256 / BLAKE3 replay digests).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use fmine_core::anchor::SourceAnchor;
use fmine_core::cert::{DeterminismClass, InputDigest};
use fmine_core::hash::{Digest32, blake3_hash, sha256};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_recon::bias::{
    BiasObservation, BiasTargetKind, HierarchicalBiasRequest, HierarchicalBiasResult,
    HierarchicalGroupPrior, MiningSourceKind, NodeBiasSpec, StandaloneNodePrior,
    fit_hierarchical_bias_posteriors,
};
use fmine_recon::certificate::{
    AttestationStatus, BalanceCertificateSummary, CertifiedFactorInterval,
    CertifiedQuantityInterval, IdentifiabilityCertificateSummary, NodeBalanceRecord,
    ParityDifferenceStatus, ParityExplanation, PosteriorCertificateSummary,
    ReconciliationCertificate, ReconciliationCertificateRequest, RefusedPairVoiRecord,
    RegisteredForecastScore,
};
use fmine_recon::gross_error::scenario::{BiasScenario, ScenarioPower, ShiftBasis};
use fmine_recon::gross_error::{
    CommitDisposition, GrossErrorPolicy, GrossErrorReport, MultiplicityCorrection,
    enforce_commit_gate, evaluate_gross_errors,
};
use fmine_recon::identifiability::{
    CandidateMeasurement, CandidateMeasurementKind, IdentifiabilityReport, MeasurementVoiRequest,
    MeasurementVoiScore, analyze_hierarchical_identifiability, evaluate_measurement_voi,
};
use fmine_recon::linear::factor::{GaussianConfidence, posterior_factor};
use fmine_recon::linear::{
    CovarianceOffDiagonal, DirectGradeReconciliationAttempt, ExtensiveChannel, LinearReconResult,
    MeasuredVariable, NamedLinearConstraint, NamedLinearRequest, VariableKey,
    reconcile_named_system, refuse_direct_grade_reconciliation,
};
use fmine_registry::toml_subset::{TomlField, TomlValue, parse_subset};
use fmine_units::Qty;

use crate::worksheet_input::markdown_cell;
use crate::{Envelope, NextAction, json_string as quote, worksheet_input};

pub(crate) const POSTERIOR_SCHEMA: &str = "fmine.recon-posterior.v1";
pub(crate) const CLOSE_VERB: &str = "recon close";
pub(crate) const CLOSE_USAGE: &str = "recon close --input <recon-posterior.toml> --out-dir <dir> (--reviewer-role <role> --against-digest <hex> | --allow-draft) [--code-revision <rev>]";
pub(crate) const POSTERIOR_NO_CLAIM: &str = "Posterior reconciliation conditioned on declared measurement error models and balance topology. reserve_disclosure_claim=false, execution_authorized=false, geotechnical_signoff=false, regulatory_compliance_claim=false (INV-002). FrankenMining never signs human attestations.";
pub(crate) const ROBOT_DOCS_JSON: &str = concat!(
    r#"{"schemas":["fmine.matched-cohorts.v1","fmine.recon-posterior.v1","fmine.gold-pack.v1"],"#,
    r#""gold_pack":"tests/recon/gold_pack.toml compares three registered contained-gold ratios per quarter. Run from a workspace with registries/ffactors.toml. Exact pack arithmetic only. No posterior or close.","#,
    r#""run_command":"recon run --input <worksheet.toml> [--code-revision <rev>] (revision for posterior worksheets only, repeat the label at close)","#,
    r#""replay_command":"recon run --replay-close <dir> [--expected-cert-digest <hex>] recomputes the worksheet and matches RCRT and FMT-CERT-1. Use an independently retained fmt_cert_digest to identify the intended close. Reviewer identity is unverified.","#,
    r#""measurement_voi":"Posterior [[voi_candidate]] rows require id, kind, description, terms, obs_sd, cost_usd and a worksheet unit_error_value_usd. Each refused pair names the cheapest candidate projected to identify both biases, or null. Campaign VOI covers all targets once. Attribution remains refused.","#,
    r#""close_command":"recon close --input <recon-posterior.toml> --out-dir <dir> (--reviewer-role <role> --against-digest <hex> | --allow-draft) [--code-revision <rev>]","#,
    r#""bias_scenarios":"Optional [[bias_scenario]] rows require id, independent_periods (positive integer as a string), basis (channel_units or percent_of_observed), and shifts (variable:signed_amount terms). Shifts persist simultaneously over independent periods with the declared covariance. Reports prospective test rejection probabilities.","#,
    r#""factor_intervals":"Ratio of same-channel reconciled point estimates with Fieller confidence limits from their joint Gaussian covariance at confidence_level. An unbounded or incompatible factor is withheld in recon run and blocks recon close.","#,
    r#""posterior_guards":["G-TOUCH-1 extensive-only (FMINE-REF-103)","G-TOUCH-2 identifiability attribution refusal (FMINE-REF-104)","G-TOUCH-4 F-factor definition_version & interval (FMINE-REF-107)","INV-005 gross-error commit gate (FMINE-REF-101)","INV-002 all four authority flags false"],"#,
    r#""attestation":"Only a posterior worksheet emits review_target_digest (BLAKE3). recon close verifies --against-digest matches review_target_digest unless --allow-draft is passed, then writes recon_certificate.rcrt, recon_certificate.cert (FMT-CERT-1), and inputs/<locator> verifiable by fmine-verify cert --inputs-dir","#,
    r#""example":"tests/recon/posterior_gb24.toml"}"#,
);

const DEFAULT_CODE_REVISION: &str = concat!("fmine-cli-", env!("CARGO_PKG_VERSION"));
const MAX_WORKSHEET_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseCommand {
    pub input: PathBuf,
    pub out_dir: PathBuf,
    pub reviewer_role: Option<String>,
    pub against_digest: Option<String>,
    pub allow_draft: bool,
    pub code_revision: Option<String>,
}

pub fn parse_close(args: &[String]) -> Result<CloseCommand, String> {
    if args.len() < 2 || args[0] != "recon" || args[1] != "close" {
        return Err(format!("expected 'fmine {CLOSE_USAGE}'"));
    }
    let mut input: Option<PathBuf> = None;
    let mut out_dir: Option<PathBuf> = None;
    let mut reviewer_role: Option<String> = None;
    let mut against_digest: Option<String> = None;
    let mut allow_draft = false;
    let mut code_revision: Option<String> = None;

    let mut i = 2usize;
    while i < args.len() {
        match args[i].as_str() {
            "--allow-draft" => {
                if allow_draft {
                    return Err("duplicate --allow-draft flag".to_string());
                }
                allow_draft = true;
                i += 1;
            }
            flag @ ("--input" | "--out-dir" | "--reviewer-role" | "--against-digest"
            | "--code-revision") => {
                let Some(val) = args.get(i + 1) else {
                    return Err(format!(
                        "missing value for {flag}; expected 'fmine {CLOSE_USAGE}'"
                    ));
                };
                if val.trim().is_empty() || val.starts_with("--") {
                    return Err(format!(
                        "invalid value for {flag}; expected 'fmine {CLOSE_USAGE}'"
                    ));
                }
                let slot = match flag {
                    "--input" => {
                        if input.replace(PathBuf::from(val)).is_some() {
                            return Err("duplicate --input flag".to_string());
                        }
                        None
                    }
                    "--out-dir" => {
                        if out_dir.replace(PathBuf::from(val)).is_some() {
                            return Err("duplicate --out-dir flag".to_string());
                        }
                        None
                    }
                    "--reviewer-role" => {
                        Some((&mut reviewer_role, "duplicate --reviewer-role flag"))
                    }
                    "--against-digest" => {
                        Some((&mut against_digest, "duplicate --against-digest flag"))
                    }
                    "--code-revision" => {
                        Some((&mut code_revision, "duplicate --code-revision flag"))
                    }
                    _ => None,
                };
                if let Some((target, dup_msg)) = slot
                    && target.replace(val.clone()).is_some()
                {
                    return Err(dup_msg.to_string());
                }
                i += 2;
            }
            other => {
                return Err(format!(
                    "unexpected argument '{other}'; expected 'fmine {CLOSE_USAGE}'"
                ));
            }
        }
    }

    let Some(input) = input else {
        return Err(format!("missing --input; expected 'fmine {CLOSE_USAGE}'"));
    };
    let Some(out_dir) = out_dir else {
        return Err(format!("missing --out-dir; expected 'fmine {CLOSE_USAGE}'"));
    };
    Ok(CloseCommand {
        input,
        out_dir,
        reviewer_role,
        against_digest,
        allow_draft,
        code_revision,
    })
}

pub(super) fn input_err(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::InputMissingOrUnreadable506, detail)
}

pub(super) fn domain_err(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, detail)
}

pub(super) fn check_keys(
    fields: &[TomlField],
    required: &[&str],
    optional: &[&str],
) -> Result<(), Refusal> {
    let mut seen = BTreeSet::new();
    for f in fields {
        if !required.contains(&f.key.as_str()) && !optional.contains(&f.key.as_str()) {
            return Err(input_err(format!(
                "unknown field '{}' at line {}",
                f.key, f.line
            )));
        }
        if !seen.insert(f.key.as_str()) {
            return Err(input_err(format!(
                "duplicate field '{}' at line {}",
                f.key, f.line
            )));
        }
    }
    for req in required {
        if !seen.contains(*req) {
            return Err(input_err(format!("missing required field '{req}'")));
        }
    }
    Ok(())
}

pub(super) fn get_field<'a>(fields: &'a [TomlField], key: &str) -> Option<&'a TomlValue> {
    fields.iter().find(|f| f.key == key).map(|f| &f.value)
}

pub(super) fn req_str<'a>(fields: &'a [TomlField], key: &str) -> Result<&'a str, Refusal> {
    match get_field(fields, key) {
        Some(TomlValue::Str(s))
            if !s.trim().is_empty()
                && s.trim() == s
                && s.len() <= 4096
                && !s.chars().any(char::is_control) =>
        {
            Ok(s.as_str())
        }
        _ => Err(input_err(format!(
            "field '{key}' must be a non-empty bounded string without edge whitespace or control characters"
        ))),
    }
}

pub(super) fn opt_str<'a>(fields: &'a [TomlField], key: &str) -> Result<Option<&'a str>, Refusal> {
    match get_field(fields, key) {
        None => Ok(None),
        Some(TomlValue::Str(s))
            if !s.trim().is_empty()
                && s.trim() == s
                && s.len() <= 4096
                && !s.chars().any(char::is_control) =>
        {
            Ok(Some(s.as_str()))
        }
        _ => Err(input_err(format!(
            "optional field '{key}' must be a non-empty bounded string without edge whitespace or control characters"
        ))),
    }
}

fn parse_f64_token(token: &str, key: &str) -> Result<f64, Refusal> {
    let val = token
        .parse::<f64>()
        .map_err(|_| domain_err(format!("field '{key}' has invalid numeric value '{token}'")))?;
    let nonzero_mantissa = token
        .split(['e', 'E'])
        .next()
        .unwrap_or("")
        .bytes()
        .any(|b| matches!(b, b'1'..=b'9'));
    if !val.is_finite() || (val == 0.0 && nonzero_mantissa) {
        return Err(domain_err(format!(
            "field '{key}' has non-finite or underflowing value '{token}'"
        )));
    }
    Ok(val)
}

pub(super) fn req_f64(fields: &[TomlField], key: &str) -> Result<f64, Refusal> {
    match get_field(fields, key) {
        Some(TomlValue::Int(n)) => Ok(*n as f64),
        Some(TomlValue::Str(s)) => parse_f64_token(s, key),
        None => Err(input_err(format!("missing required numeric field '{key}'"))),
    }
}

fn opt_u64(fields: &[TomlField], key: &str, default: u64) -> Result<u64, Refusal> {
    match get_field(fields, key) {
        None => Ok(default),
        Some(TomlValue::Int(n)) if *n >= 0 => Ok(*n as u64),
        Some(TomlValue::Str(s)) => s
            .parse::<u64>()
            .map_err(|_| domain_err(format!("field '{key}' must be an unsigned integer"))),
        _ => Err(domain_err(format!(
            "field '{key}' must be an unsigned integer"
        ))),
    }
}

pub(super) fn parse_bool_field(
    fields: &[TomlField],
    key: &str,
    default: Option<bool>,
) -> Result<bool, Refusal> {
    match get_field(fields, key) {
        None => default.ok_or_else(|| input_err(format!("missing required boolean field '{key}'"))),
        Some(TomlValue::Str(s)) if s == "true" => Ok(true),
        Some(TomlValue::Str(s)) if s == "false" => Ok(false),
        _ => Err(input_err(format!(
            "field '{key}' must be quoted \"true\" or \"false\""
        ))),
    }
}

pub(super) fn parse_terms(spec: &str, key: &str) -> Result<Vec<(String, f64)>, Refusal> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for raw in spec.split(',') {
        let piece = raw.trim();
        let Some((id_raw, coeff_raw)) = piece.split_once(':') else {
            return Err(input_err(format!(
                "field '{key}' term '{piece}' must have format 'id:coeff'"
            )));
        };
        let id = id_raw.trim();
        if id.is_empty() {
            return Err(input_err(format!("field '{key}' has empty variable id")));
        }
        if !seen.insert(id.to_string()) {
            return Err(input_err(format!(
                "field '{key}' contains duplicate variable id '{id}'"
            )));
        }
        let coeff = parse_f64_token(coeff_raw.trim(), key)?;
        out.push((id.to_string(), coeff));
    }
    if out.is_empty() {
        return Err(input_err(format!(
            "field '{key}' must list at least one term"
        )));
    }
    Ok(out)
}

fn parse_channel(raw: &str, id: &str) -> Result<ExtensiveChannel, Refusal> {
    if raw.eq_ignore_ascii_case("grade") {
        let Err(err) = refuse_direct_grade_reconciliation(&DirectGradeReconciliationAttempt {
            context: format!("variable '{id}' declared direct grade channel"),
            element: id.to_string(),
        }) else {
            return Err(Refusal::new(
                RefusalCode::NonAdditiveAverage103,
                format!("G-TOUCH-1: direct grade channel refused on variable '{id}'"),
            ));
        };
        return Err(err.to_refusal());
    }
    match raw {
        "dry_mass" => Ok(ExtensiveChannel::DryMass),
        "water_mass" => Ok(ExtensiveChannel::WaterMass),
        other => {
            if let Some(el) = other
                .strip_prefix("element_mass:")
                .or_else(|| other.strip_prefix("element:"))
                && !el.trim().is_empty()
            {
                return Ok(ExtensiveChannel::Element(el.trim().to_string()));
            }
            Err(domain_err(format!(
                "unsupported channel '{other}' on variable '{id}'; use dry_mass, water_mass, or element:<El>"
            )))
        }
    }
}

pub(super) fn parse_mining_source(raw: &str) -> Result<MiningSourceKind, Refusal> {
    match raw {
        "open_pit" => Ok(MiningSourceKind::OpenPit),
        "underground" => Ok(MiningSourceKind::Underground),
        "stockpile" => Ok(MiningSourceKind::Stockpile),
        "plant" => Ok(MiningSourceKind::Plant),
        "shared" => Ok(MiningSourceKind::Shared),
        other => Err(domain_err(format!("unknown mining source '{other}'"))),
    }
}

pub(super) fn parse_bias_target(raw: &str) -> Result<BiasTargetKind, Refusal> {
    match raw {
        "in_situ_metal" => Ok(BiasTargetKind::InSituMetal),
        "dilution" => Ok(BiasTargetKind::Dilution),
        "weightometer" => Ok(BiasTargetKind::Weightometer),
        "stockpile_survey" => Ok(BiasTargetKind::StockpileSurvey),
        "mill_sampler" => Ok(BiasTargetKind::MillSampler),
        "density" => Ok(BiasTargetKind::Density),
        "truck_payload" => Ok(BiasTargetKind::TruckPayload),
        "recovery_card" => Ok(BiasTargetKind::RecoveryCard),
        "moisture" => Ok(BiasTargetKind::Moisture),
        other => Err(domain_err(format!("unknown bias target '{other}'"))),
    }
}

fn parse_voi_kind(raw: &str) -> Result<CandidateMeasurementKind, Refusal> {
    match raw {
        "sampler_audit" => Ok(CandidateMeasurementKind::SamplerAudit),
        "cross_belt_analyser" => Ok(CandidateMeasurementKind::CrossBeltAnalyser),
        "stockpile_resurvey" => Ok(CandidateMeasurementKind::StockpileResurvey),
        "check_assay_round_robin" => Ok(CandidateMeasurementKind::CheckAssayRoundRobin),
        "density_programme" => Ok(CandidateMeasurementKind::DensityProgramme),
        "grade_control_infill" => Ok(CandidateMeasurementKind::GradeControlInfill),
        other => Err(domain_err(format!("unknown voi_candidate kind '{other}'"))),
    }
}

fn sanitize_token(s: &str) -> String {
    const MAX_SLUG_CHARS: usize = 40;
    let mut out = String::with_capacity(s.len().min(MAX_SLUG_CHARS));
    let mut truncated = false;
    for ch in s.chars() {
        if out.len() >= MAX_SLUG_CHARS {
            truncated = true;
            break;
        }
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        out.push_str("recon");
    }
    if truncated {
        let h = blake3_hash(s.as_bytes()).to_hex();
        out.push('_');
        out.push_str(&h[..8]);
    }
    out
}

fn var_label(key: &VariableKey) -> String {
    match key {
        VariableKey::Stream { stream_id, channel } => {
            format!("stream:{stream_id}:{}", channel.label())
        }
        VariableKey::InventoryDelta { node_id, channel } => {
            format!("inv:{node_id}:{}", channel.label())
        }
        VariableKey::Named { name, channel } => {
            format!("named:{name}:{}", channel.label())
        }
    }
}

fn is_lower_hex_64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_ascii_hex_64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn worksheet_locator(site: &str, period: &str) -> String {
    format!(
        "{}_{}_input.toml",
        sanitize_token(site),
        sanitize_token(period)
    )
}

fn command_word(value: &str) -> String {
    if !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b))
    {
        value.to_string()
    } else {
        format!("'{}'", value.replace('\'', "'\\''"))
    }
}

fn validate_reviewer_role(role: &str) -> Result<(), Refusal> {
    if role.trim().is_empty()
        || role.trim() != role
        || role.len() > 4096
        || role.chars().any(char::is_control)
    {
        return Err(domain_err("invalid --reviewer-role value"));
    }
    Ok(())
}

fn attestation_json(attestation: &AttestationStatus) -> String {
    match attestation {
        AttestationStatus::DraftUnreviewed => "{\"status\":\"draft_unreviewed\"}".to_string(),
        AttestationStatus::ReviewedAgainst {
            reviewer_role,
            against_digest_hex,
        } => format!(
            "{{\"status\":\"reviewed_against\",\"reviewer_role\":{},\"against_digest_hex\":{}}}",
            quote(reviewer_role),
            quote(against_digest_hex)
        ),
    }
}

fn json_f64(v: f64) -> String {
    if v.is_finite() {
        if v == 0.0 {
            "0".to_string()
        } else {
            v.to_string()
        }
    } else {
        "null".to_string()
    }
}

struct FactorSpec {
    registry_key: String,
    definition_version: String,
    numerator: String,
    denominator: String,
}

struct VoiCandSpec {
    id: String,
    kind: CandidateMeasurementKind,
    description: String,
    terms: Vec<(String, f64)>,
    obs_sd: f64,
    cost_usd: f64,
}

// RCRT v1 requires a nonempty ID and finite scalar even for the no-action case.
const NO_CANDIDATES: &str = "none_declared";
const NO_SEPARATOR: &str = "none_resolving";

struct EvaluatedPosterior {
    site: String,
    period: String,
    evidence_cut_id: String,
    error_model_version: String,
    ownership_basis: String,
    code_revision: String,
    seed_root: u64,
    confidence_level: f64,
    input_locator: String,
    input_sha256: Digest32,
    linear: LinearReconResult,
    gross_error: GrossErrorReport,
    bias_scenarios: BTreeMap<String, ScenarioPower>,
    f_factors: Vec<CertifiedFactorInterval>,
    refused_factors: Vec<(FactorSpec, Refusal)>,
    parity_notes: Vec<ParityExplanation>,
    forecast_scores: Vec<RegisteredForecastScore>,
    bias_fit: Option<HierarchicalBiasResult>,
    identifiability: Option<IdentifiabilityReport>,
    voi_scores: Vec<MeasurementVoiScore>,
    node_quantities: Vec<CertifiedQuantityInterval>,
    latent_inventories: Vec<CertifiedQuantityInterval>,
    bias_terms: Vec<CertifiedQuantityInterval>,
    cert_balance: BalanceCertificateSummary,
    cert_identifiability: IdentifiabilityCertificateSummary,
    review_target_digest: Option<String>,
}

impl EvaluatedPosterior {
    fn close_target(&self) -> Result<&str, Refusal> {
        enforce_commit_gate(&self.gross_error).map_err(|e| e.to_refusal())?;
        if let Some((_, refusal)) = self.refused_factors.first() {
            return Err(refusal.clone());
        }
        self.review_target_digest
            .as_deref()
            .ok_or_else(|| input_err("reconciliation has no review target"))
    }

    // Independent priors can have zero correlation and still carry no observations.
    // Current attribution never includes the effects of a proposed measurement.
    fn attribution(&self) -> (&'static str, Vec<&str>) {
        let Some(report) = &self.identifiability else {
            return ("no_model", Vec::new());
        };
        let withheld: Vec<_> = report
            .parameters
            .iter()
            .filter(|p| !p.identifiable)
            .map(|p| p.name.as_str())
            .collect();
        let status = if report.weighted_design.is_empty() {
            "prior_only"
        } else if report.is_fully_identifiable {
            "fully_identifiable"
        } else if withheld.len() == report.parameter_count {
            "unresolved"
        } else {
            "partially_identifiable"
        };
        (status, withheld)
    }

    fn selected_measurement(&self, pair: &RefusedPairVoiRecord) -> Option<&MeasurementVoiScore> {
        self.voi_scores
            .iter()
            .find(|s| s.id == pair.separating_measurement)
    }

    fn build_certificate(
        &self,
        attestation: AttestationStatus,
        require_admitted_balance: bool,
    ) -> Result<ReconciliationCertificate, Refusal> {
        ReconciliationCertificate::build(ReconciliationCertificateRequest {
            period_id: self.period.clone(),
            site_id: self.site.clone(),
            evidence_cut_id: self.evidence_cut_id.clone(),
            error_model_version: self.error_model_version.clone(),
            code_revision: self.code_revision.clone(),
            determinism_class: DeterminismClass::DeterministicPerIsa,
            seed_root: self.seed_root,
            ledger_anchor: None,
            inputs: vec![InputDigest::new(
                "worksheet",
                self.input_locator.clone(),
                self.input_sha256,
            )],
            parity_notes: self.parity_notes.clone(),
            balance: self.cert_balance.clone(),
            posteriors: PosteriorCertificateSummary {
                node_quantities: self.node_quantities.clone(),
                f_factors: self.f_factors.clone(),
                bias_terms: self.bias_terms.clone(),
                latent_inventories: self.latent_inventories.clone(),
            },
            identifiability: self.cert_identifiability.clone(),
            forecast_scores: self.forecast_scores.clone(),
            attestation,
            require_admitted_balance,
        })
        .map_err(|e| e.to_refusal())
    }
}

fn evaluate_posterior(
    text: &str,
    raw_sha256: Digest32,
    code_revision_override: Option<&str>,
) -> Result<EvaluatedPosterior, Refusal> {
    let doc = parse_subset(text).map_err(|e| input_err(e.to_string()))?;
    check_keys(
        &doc.top,
        &[
            "schema",
            "site",
            "period",
            "evidence_cut_id",
            "error_model_version",
            "ownership_basis",
            "confidence_level",
            "global_alpha",
            "measurement_alpha",
        ],
        &[
            "unit_error_value_usd",
            "seed_root",
            "surprise_alarm_active",
            "code_revision",
        ],
    )?;
    if req_str(&doc.top, "schema")? != POSTERIOR_SCHEMA {
        return Err(input_err(format!(
            "expected schema = \"{POSTERIOR_SCHEMA}\""
        )));
    }

    let site = req_str(&doc.top, "site")?.to_string();
    let period = req_str(&doc.top, "period")?.to_string();
    let evidence_cut_id = req_str(&doc.top, "evidence_cut_id")?.to_string();
    let error_model_version = req_str(&doc.top, "error_model_version")?.to_string();
    let ownership_basis = req_str(&doc.top, "ownership_basis")?.to_string();
    let confidence_level = req_f64(&doc.top, "confidence_level")?;
    if !(confidence_level > 0.0 && confidence_level < 1.0) {
        return Err(domain_err("confidence_level must lie strictly in (0, 1)"));
    }
    let global_alpha = req_f64(&doc.top, "global_alpha")?;
    let measurement_alpha = req_f64(&doc.top, "measurement_alpha")?;
    let unit_error_value_usd = get_field(&doc.top, "unit_error_value_usd")
        .map(|_| req_f64(&doc.top, "unit_error_value_usd"))
        .transpose()?;
    let seed_root = opt_u64(&doc.top, "seed_root", 0)?;
    let surprise_alarm_active = parse_bool_field(&doc.top, "surprise_alarm_active", Some(false))?;
    let code_revision = match code_revision_override {
        Some(rev) => rev.to_string(),
        None => opt_str(&doc.top, "code_revision")?
            .unwrap_or(DEFAULT_CODE_REVISION)
            .to_string(),
    };
    if code_revision.trim().is_empty()
        || code_revision.chars().any(char::is_control)
        || code_revision.len() > fmine_core::cert::MAX_CERT_STR_BYTES
    {
        return Err(domain_err(
            "code_revision requires a nonblank label without control characters within the FMT-CERT-1 byte limit",
        ));
    }

    let mut id_to_key: BTreeMap<String, VariableKey> = BTreeMap::new();
    let mut measurements: Vec<MeasuredVariable> = Vec::new();
    let mut covariances: Vec<CovarianceOffDiagonal> = Vec::new();
    let mut constraints: Vec<NamedLinearConstraint> = Vec::new();
    let mut scenario_specs = BTreeMap::new();
    let mut factor_specs: Vec<FactorSpec> = Vec::new();
    let mut seen_factor_keys: BTreeSet<String> = BTreeSet::new();
    let mut parity_notes: Vec<ParityExplanation> = Vec::new();
    let mut bias_groups: Vec<HierarchicalGroupPrior> = Vec::new();
    let mut bias_nodes: Vec<NodeBiasSpec> = Vec::new();
    let mut bias_obs: Vec<BiasObservation> = Vec::new();
    let mut voi_specs: Vec<VoiCandSpec> = Vec::new();
    let mut forecast_scores: Vec<RegisteredForecastScore> = Vec::new();
    let mut seen_forecast_ids: BTreeSet<String> = BTreeSet::new();

    for row in &doc.rows {
        let f = &row.fields;
        match row.table.as_str() {
            "bias_scenario" => {
                check_keys(f, &["id", "basis", "independent_periods", "shifts"], &[])?;
                let id = req_str(f, "id")?;
                let scenario = BiasScenario {
                    basis: ShiftBasis::parse(req_str(f, "basis")?).map_err(|e| e.to_refusal())?,
                    independent_periods: req_str(f, "independent_periods")?
                        .parse()
                        .map_err(|_| input_err("independent_periods must be a positive u32"))?,
                    shifts: parse_terms(req_str(f, "shifts")?, "shifts")?
                        .into_iter()
                        .map(|(k, v)| (k, Qty::new(v)))
                        .collect(),
                };
                if scenario_specs.insert(id.to_owned(), scenario).is_some() {
                    return Err(input_err(format!("duplicate bias_scenario id '{id}'")));
                }
            }
            "variable" => {
                check_keys(f, &["id", "channel", "observed", "std_dev"], &["kind"])?;
                let id = req_str(f, "id")?.to_string();
                let channel = parse_channel(req_str(f, "channel")?, &id)?;
                let observed = req_f64(f, "observed")?;
                let std_dev = req_f64(f, "std_dev")?;
                let kind = opt_str(f, "kind")?.unwrap_or("stream");
                let key = match kind {
                    "stream" => VariableKey::Stream {
                        stream_id: id.clone(),
                        channel,
                    },
                    "inventory_delta" => VariableKey::InventoryDelta {
                        node_id: id.clone(),
                        channel,
                    },
                    "named" => VariableKey::Named {
                        name: id.clone(),
                        channel,
                    },
                    other => {
                        return Err(domain_err(format!(
                            "line {}: unknown variable kind '{other}'",
                            row.line
                        )));
                    }
                };
                if id_to_key.insert(id.clone(), key.clone()).is_some() {
                    return Err(input_err(format!(
                        "line {}: duplicate variable id '{id}'",
                        row.line
                    )));
                }
                measurements.push(MeasuredVariable {
                    key,
                    observed: Qty::new(observed),
                    std_dev: Qty::new(std_dev),
                });
            }
            "covariance" => {
                check_keys(f, &["first", "second", "value"], &[])?;
                let first_id = req_str(f, "first")?;
                let second_id = req_str(f, "second")?;
                let value = req_f64(f, "value")?;
                let first = id_to_key.get(first_id).cloned().ok_or_else(|| {
                    input_err(format!(
                        "line {}: covariance references undeclared variable '{first_id}'",
                        row.line
                    ))
                })?;
                let second = id_to_key.get(second_id).cloned().ok_or_else(|| {
                    input_err(format!(
                        "line {}: covariance references undeclared variable '{second_id}'",
                        row.line
                    ))
                })?;
                covariances.push(CovarianceOffDiagonal {
                    a: first,
                    b: second,
                    covariance: Qty::new(value),
                });
            }
            "constraint" => {
                check_keys(f, &["label", "terms", "target"], &[])?;
                let label = req_str(f, "label")?.to_string();
                let raw_terms = parse_terms(req_str(f, "terms")?, "constraint.terms")?;
                let target = req_f64(f, "target")?;
                let mut terms = Vec::with_capacity(raw_terms.len());
                for (vid, coeff) in raw_terms {
                    let key = id_to_key.get(&vid).cloned().ok_or_else(|| {
                        input_err(format!(
                            "line {}: constraint '{label}' references undeclared variable '{vid}'",
                            row.line
                        ))
                    })?;
                    terms.push((key, Qty::new(coeff)));
                }
                constraints.push(NamedLinearConstraint {
                    label,
                    terms,
                    target: Qty::new(target),
                });
            }
            "f_factor" => {
                check_keys(
                    f,
                    &[
                        "registry_key",
                        "definition_version",
                        "numerator",
                        "denominator",
                    ],
                    &[],
                )?;
                let registry_key = req_str(f, "registry_key")?.to_string();
                if !seen_factor_keys.insert(registry_key.clone()) {
                    return Err(input_err(format!(
                        "line {}: duplicate f_factor registry_key '{registry_key}'",
                        row.line
                    )));
                }
                let definition_version = match get_field(f, "definition_version") {
                    Some(TomlValue::Str(s)) => s.clone(),
                    _ => String::new(),
                };
                if definition_version.trim().is_empty() {
                    return Err(Refusal::new(
                        RefusalCode::UndeclaredUnitBasisOrTz107,
                        format!(
                            "line {}: G-TOUCH-4 requires non-empty definition_version for F-factor '{registry_key}'",
                            row.line
                        ),
                    ));
                }
                if definition_version.len() > 4096
                    || definition_version.trim() != definition_version
                    || definition_version.chars().any(char::is_control)
                {
                    return Err(input_err(format!(
                        "line {}: f_factor '{registry_key}' definition_version must be bounded text without edge whitespace or control chars",
                        row.line
                    )));
                }
                factor_specs.push(FactorSpec {
                    registry_key,
                    definition_version,
                    numerator: req_str(f, "numerator")?.to_string(),
                    denominator: req_str(f, "denominator")?.to_string(),
                });
            }
            "parity" => {
                check_keys(
                    f,
                    &[
                        "metric_id",
                        "site_value",
                        "recomputed_value",
                        "status",
                        "rationale",
                    ],
                    &[],
                )?;
                let status = match req_str(f, "status")? {
                    "explained" => ParityDifferenceStatus::Explained,
                    "refused" => ParityDifferenceStatus::Refused,
                    other => {
                        return Err(domain_err(format!(
                            "line {}: parity status must be 'explained' or 'refused', got '{other}'",
                            row.line
                        )));
                    }
                };
                parity_notes.push(ParityExplanation {
                    metric_id: req_str(f, "metric_id")?.to_string(),
                    site_value: Qty::new(req_f64(f, "site_value")?),
                    recomputed_value: Qty::new(req_f64(f, "recomputed_value")?),
                    status,
                    rationale: req_str(f, "rationale")?.to_string(),
                });
            }
            "bias_group" => {
                check_keys(
                    f,
                    &[
                        "group_id",
                        "source",
                        "target",
                        "hyper_mean",
                        "hyper_sd",
                        "between_node_sd",
                    ],
                    &[],
                )?;
                bias_groups.push(HierarchicalGroupPrior {
                    group_id: req_str(f, "group_id")?.to_string(),
                    source: parse_mining_source(req_str(f, "source")?)?,
                    target: parse_bias_target(req_str(f, "target")?)?,
                    hyper_mean: Qty::new(req_f64(f, "hyper_mean")?),
                    hyper_sd: Qty::new(req_f64(f, "hyper_sd")?),
                    between_node_sd: Qty::new(req_f64(f, "between_node_sd")?),
                    refclass_id: None,
                });
            }
            "bias_node" => {
                check_keys(
                    f,
                    &["node_id", "source", "target"],
                    &["group_id", "prior_mean", "prior_sd"],
                )?;
                let group_id = opt_str(f, "group_id")?.map(ToString::to_string);
                let standalone_prior =
                    if get_field(f, "prior_mean").is_some() || get_field(f, "prior_sd").is_some() {
                        Some(StandaloneNodePrior {
                            mean: Qty::new(req_f64(f, "prior_mean")?),
                            std_dev: Qty::new(req_f64(f, "prior_sd")?),
                        })
                    } else {
                        None
                    };
                bias_nodes.push(NodeBiasSpec {
                    node_id: req_str(f, "node_id")?.to_string(),
                    source: parse_mining_source(req_str(f, "source")?)?,
                    target: parse_bias_target(req_str(f, "target")?)?,
                    group_id,
                    standalone_prior,
                    refclass_id: None,
                });
            }
            "bias_obs" => {
                check_keys(
                    f,
                    &["label", "terms", "observed", "obs_sd"],
                    &["period_index"],
                )?;
                let period_index_u64 = opt_u64(f, "period_index", 0)?;
                let period_index = u32::try_from(period_index_u64).map_err(|_| {
                    input_err(format!(
                        "line {}: period_index {period_index_u64} exceeds u32::MAX",
                        row.line
                    ))
                })?;
                bias_obs.push(BiasObservation {
                    label: req_str(f, "label")?.to_string(),
                    period_index,
                    terms: parse_terms(req_str(f, "terms")?, "bias_obs.terms")?
                        .into_iter()
                        .map(|(k, v)| (k, Qty::new(v)))
                        .collect(),
                    observed: Qty::new(req_f64(f, "observed")?),
                    obs_sd: Qty::new(req_f64(f, "obs_sd")?),
                });
            }
            "voi_candidate" => {
                check_keys(
                    f,
                    &["id", "kind", "description", "terms", "obs_sd", "cost_usd"],
                    &[],
                )?;
                let id = req_str(f, "id")?;
                if matches!(id.trim(), NO_CANDIDATES | NO_SEPARATOR) {
                    return Err(input_err(format!("reserved voi_candidate id '{id}'")));
                }
                voi_specs.push(VoiCandSpec {
                    id: id.to_string(),
                    kind: parse_voi_kind(req_str(f, "kind")?)?,
                    description: req_str(f, "description")?.to_string(),
                    terms: parse_terms(req_str(f, "terms")?, "voi_candidate.terms")?,
                    obs_sd: req_f64(f, "obs_sd")?,
                    cost_usd: req_f64(f, "cost_usd")?,
                });
            }
            "forecast_score" => {
                check_keys(
                    f,
                    &[
                        "forecast_id",
                        "forecast_digest_hex",
                        "realized_mean",
                        "interval_covered",
                        "crps",
                    ],
                    &[],
                )?;
                let forecast_id = req_str(f, "forecast_id")?.to_string();
                if !seen_forecast_ids.insert(forecast_id.clone()) {
                    return Err(input_err(format!(
                        "line {}: duplicate forecast_score forecast_id '{forecast_id}'",
                        row.line
                    )));
                }
                let forecast_digest_hex = req_str(f, "forecast_digest_hex")?.to_string();
                if !is_lower_hex_64(&forecast_digest_hex) {
                    return Err(input_err(format!(
                        "line {}: forecast_score '{forecast_id}' forecast_digest_hex must be 64 lowercase hex characters",
                        row.line
                    )));
                }
                forecast_scores.push(RegisteredForecastScore {
                    forecast_id,
                    forecast_digest_hex,
                    realized_mean: Qty::new(req_f64(f, "realized_mean")?),
                    interval_covered: parse_bool_field(f, "interval_covered", None)?,
                    crps: Qty::new(req_f64(f, "crps")?),
                });
            }
            other => {
                return Err(input_err(format!(
                    "line {}: unexpected table '[[{other}]]'",
                    row.line
                )));
            }
        }
    }

    if measurements.is_empty() || constraints.is_empty() {
        return Err(input_err(
            "posterior reconciliation requires at least one [[variable]] and one [[constraint]]",
        ));
    }

    let linear = reconcile_named_system(&NamedLinearRequest {
        measurements,
        off_diagonal_covariances: covariances,
        constraints,
    })
    .map_err(|e| e.to_refusal())?;

    let policy = GrossErrorPolicy {
        global_alpha: Qty::new(global_alpha),
        measurement_alpha: Qty::new(measurement_alpha),
        multiplicity: MultiplicityCorrection::Sidak,
        target_power: Qty::new(0.80),
        periods_per_quarter: 3,
    };
    let gross_error = evaluate_gross_errors(&linear, &policy).map_err(|e| e.to_refusal())?;

    let bias_scenarios = scenario_specs
        .into_iter()
        .map(|(id, spec)| {
            spec.evaluate(&id_to_key, &linear, &policy)
                .map(|power| (id, power))
                .map_err(|e| e.to_refusal())
        })
        .collect::<Result<_, _>>()?;
    let confidence = GaussianConfidence::try_from(confidence_level)?;
    let z_crit = confidence.critical_value().value();

    let mut node_quantities = Vec::new();
    let mut latent_inventories = Vec::new();
    for (idx, key) in linear.variables.iter().enumerate() {
        let mean = linear.estimates[idx].value();
        let sd = linear.posterior_std_devs[idx].value();
        let ci_lower = mean - z_crit * sd;
        let ci_upper = mean + z_crit * sd;
        if !(mean.is_finite() && sd.is_finite() && ci_lower.is_finite() && ci_upper.is_finite()) {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!(
                    "non-finite posterior interval on variable '{}'",
                    var_label(key)
                ),
            ));
        }
        let entry = CertifiedQuantityInterval {
            id: var_label(key),
            mean: Qty::new(mean),
            std_dev: Qty::new(sd),
            ci_lower: Qty::new(ci_lower),
            ci_upper: Qty::new(ci_upper),
        };
        if matches!(key, VariableKey::InventoryDelta { .. }) {
            latent_inventories.push(entry);
        } else {
            node_quantities.push(entry);
        }
    }

    // Invert the joint Gaussian contrast for each same-channel ratio.
    let mut f_factors = Vec::with_capacity(factor_specs.len());
    let mut refused_factors = Vec::new();
    for fs in factor_specs {
        let num_key = id_to_key.get(&fs.numerator).ok_or_else(|| {
            input_err(format!(
                "f_factor '{}' references unknown numerator '{}'",
                fs.registry_key, fs.numerator
            ))
        })?;
        let den_key = id_to_key.get(&fs.denominator).ok_or_else(|| {
            input_err(format!(
                "f_factor '{}' references unknown denominator '{}'",
                fs.registry_key, fs.denominator
            ))
        })?;
        match posterior_factor(&linear, num_key, den_key, confidence) {
            Ok(bounds) => f_factors.push(CertifiedFactorInterval {
                registry_key: fs.registry_key,
                definition_version: fs.definition_version,
                mean: bounds.estimate,
                ci_lower: bounds.lower,
                ci_upper: bounds.upper,
            }),
            Err(mut refusal) if matches!(refusal.code, "FMINE-REF-107" | "FMINE-REF-202") => {
                refusal.what = format!(
                    "{} (F-factor '{}' version '{}')",
                    refusal.what, fs.registry_key, fs.definition_version
                );
                refused_factors.push((fs, refusal));
            }
            Err(other) => return Err(other),
        }
    }

    // Optional hierarchical bias posteriors + identifiability + Measurement VOI.
    let mut bias_fit = None;
    let mut identifiability = None;
    let mut voi_scores = Vec::new();
    let mut refused_pairs = Vec::new();
    let mut bias_terms = Vec::new();

    if !bias_nodes.is_empty() {
        let fit = fit_hierarchical_bias_posteriors(&HierarchicalBiasRequest {
            evidence_cut_id: evidence_cut_id.clone(),
            confidence_level: Qty::new(confidence_level),
            surprise_alarm_active,
            groups: bias_groups,
            nodes: bias_nodes,
            observations: bias_obs,
        })
        .map_err(|e| e.to_refusal())?;

        for p in &fit.node_posteriors {
            bias_terms.push(CertifiedQuantityInterval {
                id: format!("bias:{}", p.id),
                mean: p.posterior_mean,
                std_dev: p.posterior_sd,
                ci_lower: p.ci_lower,
                ci_upper: p.ci_upper,
            });
        }

        let id_rep = analyze_hierarchical_identifiability(&fit).map_err(|e| e.to_refusal())?;
        if !voi_specs.is_empty() {
            let unit_error_value_usd = unit_error_value_usd.ok_or_else(|| {
                input_err("unit_error_value_usd is required to value a [[voi_candidate]]")
            })?;
            let k = id_rep.parameter_count;
            let mut candidates = Vec::with_capacity(voi_specs.len());
            for vc in &voi_specs {
                let mut design_row = vec![0.0_f64; k];
                for (pid, coeff) in &vc.terms {
                    let Some(pos) = id_rep.parameter_names.iter().position(|n| n == pid) else {
                        return Err(input_err(format!(
                            "voi_candidate '{}' references unknown bias node '{pid}'",
                            vc.id
                        )));
                    };
                    design_row[pos] += *coeff;
                }
                candidates.push(CandidateMeasurement {
                    id: vc.id.clone(),
                    kind: vc.kind,
                    description: vc.description.clone(),
                    design_row: design_row.into_iter().map(Qty::new).collect(),
                    obs_sd: Qty::new(vc.obs_sd),
                    cost_usd: Qty::new(vc.cost_usd),
                });
            }
            voi_scores = evaluate_measurement_voi(&MeasurementVoiRequest {
                baseline: &id_rep,
                unit_error_value_usd: Qty::new(unit_error_value_usd),
                target_indices: Vec::new(),
                candidates,
            })
            .map_err(|e| e.to_refusal())?;
        }

        let no_action = if voi_scores.is_empty() {
            NO_CANDIDATES
        } else {
            NO_SEPARATOR
        };
        for pair in &id_rep.confounded_pairs {
            let selected = pair.cheapest_separator(&voi_scores);
            refused_pairs.push(RefusedPairVoiRecord {
                first: pair.first.clone(),
                second: pair.second.clone(),
                correlation: pair.correlation,
                determined_contrast: id_rep.pair_contrast(pair).unwrap_or_else(|| "none".into()),
                separating_measurement: selected.map_or(no_action, |s| s.id.as_str()).to_owned(),
                net_voi_usd: selected.map_or(Qty::new(0.0), |s| s.net_voi_usd),
            });
        }

        bias_fit = Some(fit);
        identifiability = Some(id_rep);
    } else if !bias_groups.is_empty() || !bias_obs.is_empty() || !voi_specs.is_empty() {
        return Err(input_err(
            "[[bias_group]], [[bias_obs]], or [[voi_candidate]] requires at least one [[bias_node]]",
        ));
    }

    let node_residuals: Vec<NodeBalanceRecord> = linear
        .constraint_names
        .iter()
        .enumerate()
        .map(|(i, lbl)| NodeBalanceRecord {
            node_label: lbl.clone(),
            raw_residual: linear.raw_residuals[i],
            reconciled_residual: linear.reconciled_residuals[i],
        })
        .collect();
    let flagged_suspects: Vec<String> = gross_error
        .suspect_ranking
        .iter()
        .filter(|s| s.flagged)
        .map(|s| var_label(&s.variable))
        .collect();
    let degrees_of_freedom = u32::try_from(gross_error.degrees_of_freedom).map_err(|_| {
        Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "degrees_of_freedom exceeds u32::MAX",
        )
    })?;
    let cert_balance = BalanceCertificateSummary {
        node_residuals,
        chi_square: gross_error.global_chi_square,
        degrees_of_freedom,
        global_p_value: gross_error.global_p_value,
        max_relative_closure_error: linear.max_relative_closure_error,
        disposition: gross_error.disposition,
        flagged_suspects,
    };
    let cert_identifiability = match &identifiability {
        Some(rep) => IdentifiabilityCertificateSummary {
            observation_rank: u32::try_from(rep.observation_rank).map_err(|_| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    "observation_rank exceeds u32::MAX",
                )
            })?,
            parameter_count: u32::try_from(rep.parameter_count).map_err(|_| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    "parameter_count exceeds u32::MAX",
                )
            })?,
            refused_pairs,
        },
        None => IdentifiabilityCertificateSummary {
            observation_rank: 0,
            parameter_count: 0,
            refused_pairs: Vec::new(),
        },
    };
    let input_locator = worksheet_locator(&site, &period);

    let mut eval = EvaluatedPosterior {
        site,
        period,
        evidence_cut_id,
        error_model_version,
        ownership_basis,
        code_revision,
        seed_root,
        confidence_level,
        input_locator,
        input_sha256: raw_sha256,
        linear,
        gross_error,
        bias_scenarios,
        f_factors,
        refused_factors,
        parity_notes,
        forecast_scores,
        bias_fit,
        identifiability,
        voi_scores,
        node_quantities,
        latent_inventories,
        bias_terms,
        cert_balance,
        cert_identifiability,
        review_target_digest: None,
    };
    let preview = eval.build_certificate(AttestationStatus::DraftUnreviewed, false)?;
    if eval.refused_factors.is_empty() {
        eval.review_target_digest = Some(preview.replay_digest_blake3.to_hex());
    }
    Ok(eval)
}

fn render_markdown(
    eval: &EvaluatedPosterior,
    anchor: &SourceAnchor,
    closed_cert: Option<&ReconciliationCertificate>,
    heading: &str,
) -> String {
    let mut md = String::new();
    let _ = writeln!(md, "# {heading}\n");
    let _ = writeln!(
        md,
        "{} · {} · cut `{}` · error model `{}` · {}\n",
        markdown_cell(&eval.site),
        markdown_cell(&eval.period),
        markdown_cell(&eval.evidence_cut_id),
        markdown_cell(&eval.error_model_version),
        markdown_cell(&eval.ownership_basis),
    );
    let disp_str = match eval.gross_error.disposition {
        CommitDisposition::Admit => "admit",
        CommitDisposition::RefuseForInvestigation => "refuse_for_investigation",
    };
    let _ = writeln!(
        md,
        "## Balance & Gross-Error Diagnostics\n\n- Global chi-square: `{:.4}` (df = {}, p = `{:.4}`, crit = `{:.4}`)\n- Max relative closure error: `{:.3e}` (`PO-TOUCH-1`)\n- Commit disposition (`INV-005`): `{disp_str}`\n",
        eval.gross_error.global_chi_square.value(),
        eval.gross_error.degrees_of_freedom,
        eval.gross_error.global_p_value.value(),
        eval.gross_error.global_critical_value.value(),
        eval.linear.max_relative_closure_error.value(),
    );
    md.push_str(
        "\n| Variable | Observed | Reconciled | Adjustment | Posterior SD | Norm Adj (z) |\n|---|---:|---:|---:|---:|---:|\n",
    );
    for (i, key) in eval.linear.variables.iter().enumerate() {
        let z_str = eval.linear.normalized_adjustments[i]
            .map_or_else(|| "n/a".to_string(), |z| format!("{:+.3}", z.value()));
        let _ = writeln!(
            md,
            "| {} | {:.4} | {:.4} | {:+.4} | {:.4} | {} |",
            markdown_cell(&var_label(key)),
            eval.linear.observed[i].value(),
            eval.linear.estimates[i].value(),
            eval.linear.adjustments[i].value(),
            eval.linear.posterior_std_devs[i].value(),
            z_str,
        );
    }

    if !eval.bias_scenarios.is_empty() {
        md.push_str("\n## Prospective bias detection power\n\nPersistent shifts over independent periods under the worksheet covariance.\n");
        for (id, scenario) in &eval.bias_scenarios {
            let _ = writeln!(
                md,
                "\n### {}\n\nGlobal rejection probability {:.2}% over {} independent period(s).\n",
                markdown_cell(id),
                100.0 * scenario.analysis.global_power.value(),
                scenario.independent_periods
            );
            md.push_str("| Shifted measurement | Declared shift | Basis | Channel-unit change |\n|---|---:|---|---:|\n");
            for shift in &scenario.shifts {
                let _ = writeln!(
                    md,
                    "| {} | {} | {} | {} |",
                    markdown_cell(&var_label(&shift.variable)),
                    shift.declared.value(),
                    scenario.basis.label(),
                    shift.channel_delta.value()
                );
            }
            md.push_str("\n| Measurement test | Rejection probability |\n|---|---:|\n");
            for test in &scenario.analysis.per_variable_power {
                let _ = writeln!(
                    md,
                    "| {} | {:.2}% |",
                    markdown_cell(&var_label(&test.variable)),
                    100.0 * test.detection_power.value()
                );
            }
        }
    }
    if !eval.f_factors.is_empty() || !eval.refused_factors.is_empty() {
        let _ = writeln!(
            md,
            "\n## F-Factors (`G-TOUCH-4`)\n\nFieller confidence sets at {:.2}% for ratios of same-channel reconciled estimates.",
            100.0 * eval.confidence_level
        );
    }
    if !eval.f_factors.is_empty() {
        md.push_str("\n| Registry Key | Version | Estimate | CI Lower | CI Upper |\n|---|---|---:|---:|---:|\n");
        for ff in &eval.f_factors {
            let _ = writeln!(
                md,
                "| {} | {} | {:.5} | {:.5} | {:.5} |",
                markdown_cell(&ff.registry_key),
                markdown_cell(&ff.definition_version),
                ff.mean.value(),
                ff.ci_lower.value(),
                ff.ci_upper.value(),
            );
        }
    }

    for (_, refusal) in &eval.refused_factors {
        let _ = writeln!(
            md,
            "\nWithheld (`{}`): {}.",
            refusal.code,
            markdown_cell(&refusal.what)
        );
    }
    if let Some(id_rep) = &eval.identifiability {
        let _ = writeln!(
            md,
            "\n## Bias Posteriors & Identifiability (`G-TOUCH-2`)\n\n- Observation operator rank: `{}/{}` (fully identifiable: `{}`)\n",
            id_rep.observation_rank, id_rep.parameter_count, id_rep.is_fully_identifiable
        );
        let pairs = &eval.cert_identifiability.refused_pairs;
        let (status, withheld) = eval.attribution();
        match status {
            "prior_only" => md.push_str(
                "No bias observations were supplied. Only the declared priors are available.\n\n",
            ),
            "partially_identifiable" => {
                md.push_str("Only some biases can be identified separately.\n\n")
            }
            _ => {}
        }
        if !withheld.is_empty() {
            let _ = writeln!(
                md,
                "Separate attribution refused (FMINE-REF-104) for {}.",
                withheld
                    .iter()
                    .map(|name| markdown_cell(name))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        if !pairs.is_empty() {
            md.push_str(
                "\nEach option below is the cheapest declared measurement projected to identify both biases. Net value covers all targets once per campaign. A nonpositive value gives no modeled benefit after cost. No spend is authorized.\n\n| Confounded pair | Corr | Determined contrast | Lowest-cost separator | Cost (USD) | Net VOI (USD) |\n|---|---:|---|---|---:|---:|\n",
            );
            for rp in pairs {
                let option = match eval.selected_measurement(rp) {
                    Some(s) => format!(
                        "{} | {:.2} | {:.2}",
                        markdown_cell(&s.id),
                        s.cost_usd.value(),
                        rp.net_voi_usd.value()
                    ),
                    None if rp.separating_measurement == NO_CANDIDATES => {
                        "No candidates declared | — | —".into()
                    }
                    None => "No candidate separates both biases | — | —".into(),
                };
                let _ = writeln!(
                    md,
                    "| {} / {} | {:.3} | {} | {option} |",
                    markdown_cell(&rp.first),
                    markdown_cell(&rp.second),
                    rp.correlation.value(),
                    markdown_cell(&rp.determined_contrast),
                );
            }
        }
        if !eval.voi_scores.is_empty() {
            md.push_str("\n### Candidate measurements\n\nEach scenario adds just one measurement to the original observations. The ranking favors full identification, then higher modeled net value. Lower variance alone cannot establish a cause.\n\n| Campaign | Identifiable biases after | Variance reduction by bias | Rank | Max absolute correlation | Cost (USD) | Net VOI (USD) |\n|---|---|---|---:|---:|---:|---:|\n");
            for s in &eval.voi_scores {
                let names = if s.identifiable_after.is_empty() {
                    "—".into()
                } else {
                    s.identifiable_after.join(", ")
                };
                let reductions = s
                    .variance_reduction_by_target
                    .iter()
                    .map(|(name, r)| format!("{} {:.1}%", markdown_cell(name), 100.0 * r.value()))
                    .collect::<Vec<_>>()
                    .join(", ");
                let _ = writeln!(
                    md,
                    "| {} ({}) | {} | {reductions} | {}/{} | {:.3} | {:.2} | {:.2} |",
                    markdown_cell(&s.id),
                    markdown_cell(&s.description),
                    markdown_cell(&names),
                    s.post_rank,
                    id_rep.parameter_count,
                    s.max_abs_corr_after.value(),
                    s.cost_usd.value(),
                    s.net_voi_usd.value()
                );
            }
        }
    } else {
        md.push_str("\nNo bias model was supplied. Attribution was not evaluated.\n");
    }

    let _ = writeln!(
        md,
        "\n## Digest & Attestation\n\n- Declared code revision (unverified) `{}`\n- Review target digest (BLAKE3): `{}`",
        markdown_cell(&eval.code_revision),
        eval.review_target_digest
            .as_deref()
            .unwrap_or("unavailable")
    );
    if let Some(cert) = closed_cert {
        let _ = writeln!(
            md,
            "- Sealed certificate replay digest (BLAKE3): `{}`\n- Sealed payload SHA-256: `{}`",
            cert.replay_digest_blake3.to_hex(),
            cert.payload_sha256.to_hex(),
        );
        match &cert.attestation {
            AttestationStatus::DraftUnreviewed => {
                md.push_str("- Attestation: `draft_unreviewed`\n");
            }
            AttestationStatus::ReviewedAgainst {
                reviewer_role,
                against_digest_hex,
            } => {
                let _ = writeln!(
                    md,
                    "- Attestation: `reviewed_against` by `{}` against `{}`",
                    markdown_cell(reviewer_role),
                    against_digest_hex
                );
            }
        }
    }
    let _ = writeln!(
        md,
        "\nSource {} (SHA-256 `{}`).\n\n{POSTERIOR_NO_CLAIM}",
        markdown_cell(&anchor.artifact_path),
        Digest32(anchor.artifact_sha256)
    );
    md
}

fn posterior_core_json(eval: &EvaluatedPosterior, source_json: &str) -> String {
    let disp = match eval.gross_error.disposition {
        CommitDisposition::Admit => "admit",
        CommitDisposition::RefuseForInvestigation => "refuse_for_investigation",
    };
    let vars_json: Vec<String> = eval
        .linear
        .variables
        .iter()
        .enumerate()
        .map(|(i, k)| {
            let z = eval.linear.normalized_adjustments[i]
                .map_or_else(|| "null".to_string(), |v| json_f64(v.value()));
            format!(
                "{{\"variable\":{},\"observed\":{},\"reconciled\":{},\"adjustment\":{},\"posterior_sd\":{},\"normalized_adjustment\":{z}}}",
                quote(&var_label(k)),
                json_f64(eval.linear.observed[i].value()),
                json_f64(eval.linear.estimates[i].value()),
                json_f64(eval.linear.adjustments[i].value()),
                json_f64(eval.linear.posterior_std_devs[i].value()),
            )
        })
        .collect();
    let ff_json: Vec<String> = eval
        .f_factors
        .iter()
        .map(|f| {
            format!(
                "{{\"registry_key\":{},\"definition_version\":{},\"mean\":{},\"ci_lower\":{},\"ci_upper\":{}}}",
                quote(&f.registry_key),
                quote(&f.definition_version),
                json_f64(f.mean.value()),
                json_f64(f.ci_lower.value()),
                json_f64(f.ci_upper.value()),
            )
        })
        .collect();
    let refused_factors: Vec<_> = eval.refused_factors.iter().map(|(spec, refusal)| format!(
        r#"{{"registry_key":{},"definition_version":{},"numerator":{},"denominator":{},"refusal_code":{},"reason":{}}}"#,
        quote(&spec.registry_key),quote(&spec.definition_version),quote(&spec.numerator),quote(&spec.denominator),
        quote(refusal.code),quote(&refusal.what))).collect();
    let refused_json: Vec<String> = eval
        .cert_identifiability
        .refused_pairs
        .iter()
        .map(|rp| {
            let selected = eval.selected_measurement(rp);
            let selection = match selected {
                Some(_) if rp.net_voi_usd.value() <= 0.0 => "lowest_cost_nonpositive_net",
                Some(_) => "lowest_cost",
                None if rp.separating_measurement == NO_CANDIDATES => "no_candidates",
                None => "no_resolving_candidate",
            };
            format!(
                "{{\"first\":{},\"second\":{},\"correlation\":{},\"refusal_code\":\"FMINE-REF-104\",\"determined_contrast\":{},\"separating_measurement\":{},\"selection\":\"{selection}\",\"cost_usd\":{},\"net_voi_usd\":{}}}",
                quote(&rp.first),
                quote(&rp.second),
                json_f64(rp.correlation.value()),
                quote(&rp.determined_contrast),
                selected.map_or_else(|| "null".into(), |s| quote(&s.id)),
                selected.map_or_else(|| "null".into(), |s| json_f64(s.cost_usd.value())),
                selected.map_or_else(|| "null".into(), |_| json_f64(rp.net_voi_usd.value())),
            )
        })
        .collect();
    let mdb_json: Vec<String> = eval
        .gross_error
        .detectable_biases
        .iter()
        .map(|m| {
            let q_pct = m
                .measurement_mdb_quarter_pct
                .map_or_else(|| "null".to_string(), |v| json_f64(v.value()));
            format!(
                "{{\"variable\":{},\"single_period_mdb\":{},\"quarter_mdb\":{},\"quarter_mdb_pct\":{q_pct}}}",
                quote(&var_label(&m.variable)),
                json_f64(m.measurement_mdb_single_period.value()),
                json_f64(m.measurement_mdb_quarter.value()),
            )
        })
        .collect();
    let mut scenarios = Vec::new();
    for (id, scenario) in &eval.bias_scenarios {
        let shifts: Vec<_> = scenario
            .shifts
            .iter()
            .map(|shift| {
                format!(
                    r#"{{"variable":{},"declared":{},"observed":{},"channel_delta":{}}}"#,
                    quote(&var_label(&shift.variable)),
                    shift.declared.value(),
                    shift.observed.value(),
                    shift.channel_delta.value()
                )
            })
            .collect();
        let mut tests = Vec::new();
        for test in &scenario.analysis.per_variable_power {
            tests.push(format!(
                r#"{{"variable":{},"expected_z":{},"power":{}}}"#,
                quote(&var_label(&test.variable)),
                test.non_centrality_mean.value(),
                test.detection_power.value()
            ));
        }
        let analysis = &scenario.analysis;
        scenarios.push(format!(r#"{{"id":{},"basis":{},"independent_periods":{},"shifts":[{}],"global_noncentrality":{},"global_critical_value":{},"global_power":{},"measurement_z_critical":{},"measurement_tests":[{}]}}"#,
            quote(id),quote(scenario.basis.label()),scenario.independent_periods,shifts.join(","),
            analysis.global_non_centrality.value(),analysis.global_critical_value.value(),analysis.global_power.value(),
            analysis.measurement_z_critical.value(),tests.join(",")));
    }
    let voi_json: Vec<String> = eval
        .voi_scores
        .iter()
        .map(|s| {
            let reductions = s.variance_reduction_by_target.iter()
                .map(|(name, r)| format!("{}:{}", quote(name), json_f64(r.value())))
                .collect::<Vec<_>>().join(",");
            format!(
                "{{\"id\":{},\"kind\":{},\"resolves_identifiability\":{},\"post_rank\":{},\"identifiable_after\":[{}],\"variance_reduction_fraction\":{{{reductions}}},\"max_abs_corr_after\":{},\"expected_value_usd\":{},\"cost_usd\":{},\"net_voi_usd\":{}}}",
                quote(&s.id),
                quote(s.kind.as_str()),
                s.resolves_identifiability,
                s.post_rank,
                s.identifiable_after.iter().map(|name| quote(name)).collect::<Vec<_>>().join(","),
                json_f64(s.max_abs_corr_after.value()),
                json_f64(s.expected_value_usd.value()),
                json_f64(s.cost_usd.value()),
                json_f64(s.net_voi_usd.value()),
            )
        })
        .collect();
    let bias_digest = eval
        .bias_fit
        .as_ref()
        .map_or_else(|| "null".to_string(), |b| quote(&b.update_event.digest_hex));
    let (status, withheld) = eval.attribution();
    let code = if withheld.is_empty() {
        "null"
    } else {
        r#""FMINE-REF-104""#
    };
    let names = withheld
        .iter()
        .map(|name| quote(name))
        .collect::<Vec<_>>()
        .join(",");

    format!(
        "\"source\":{source_json},\"code_revision\":{},\"site\":{},\"period\":{},\"evidence_cut_id\":{},\"error_model_version\":{},\"ownership_basis\":{},\"confidence_level\":{},\"linear_digest_blake3\":{},\"bias_digest_blake3\":{bias_digest},\"review_target_digest\":{},\"balance\":{{\"chi_square\":{},\"degrees_of_freedom\":{},\"global_p_value\":{},\"global_critical_value\":{},\"max_relative_closure_error\":{},\"disposition\":{},\"flagged_suspects\":[{}]}},\"variables\":[{}],\"detectable_biases\":[{}],\"bias_scenarios\":[{}],\"factor_interval_method\":\"fieller_gaussian_contrast\",\"f_factors\":[{}],\"refused_factors\":[{}],\"identifiability\":{{\"observation_rank\":{},\"parameter_count\":{},\"attribution_status\":\"{status}\",\"attribution_refusal_code\":{code},\"withheld_parameters\":[{names}],\"refused_pairs\":[{}],\"measurement_voi\":[{}]}},\"authority_flags\":{{\"reserve_disclosure_claim\":false,\"execution_authorized\":false,\"geotechnical_signoff\":false,\"regulatory_compliance_claim\":false}}",
        quote(&eval.code_revision),
        quote(&eval.site),
        quote(&eval.period),
        quote(&eval.evidence_cut_id),
        quote(&eval.error_model_version),
        quote(&eval.ownership_basis),
        json_f64(eval.confidence_level),
        quote(&eval.linear.digest_hex),
        eval.review_target_digest
            .as_deref()
            .map_or_else(|| "null".into(), quote),
        json_f64(eval.gross_error.global_chi_square.value()),
        eval.gross_error.degrees_of_freedom,
        json_f64(eval.gross_error.global_p_value.value()),
        json_f64(eval.gross_error.global_critical_value.value()),
        json_f64(eval.linear.max_relative_closure_error.value()),
        quote(disp),
        eval.cert_balance
            .flagged_suspects
            .iter()
            .map(|s| quote(s))
            .collect::<Vec<_>>()
            .join(","),
        vars_json.join(","),
        mdb_json.join(","),
        scenarios.join(","),
        ff_json.join(","),
        refused_factors.join(","),
        eval.cert_identifiability.observation_rank,
        eval.cert_identifiability.parameter_count,
        refused_json.join(","),
        voi_json.join(","),
    )
}

pub(super) fn run_posterior(
    text: &str,
    anchor: &SourceAnchor,
    input_path: &Path,
    revision: Option<&str>,
) -> Result<Envelope, Refusal> {
    let raw_sha = Digest32(anchor.artifact_sha256);
    let eval = evaluate_posterior(text, raw_sha, revision)?;
    let source_json = worksheet_input::source_json(anchor, text.len());
    let core = posterior_core_json(&eval, &source_json);
    let payload = format!("{{\"schema\":\"fmine.recon-posterior-result.v1\",{core}}}");
    let markdown = render_markdown(
        &eval,
        anchor,
        None,
        "Touchstone Posterior Reconciliation Run",
    );
    let next = match (
        eval.gross_error.disposition,
        eval.review_target_digest.as_deref(),
    ) {
        (CommitDisposition::Admit, Some(digest)) => vec![NextAction::new(
            format!(
                "fmine recon close --input {}{} --out-dir <out-dir> --reviewer-role <role> --against-digest {}",
                command_word(&input_path.to_string_lossy()),
                revision.map_or_else(String::new, |label| format!(
                    " --code-revision {}",
                    command_word(label)
                )),
                digest
            ),
            "Seal attested ReconciliationCertificate and FMT-CERT-1 after human review of this digest",
        )],
        (CommitDisposition::Admit, None) => vec![NextAction::new(
            "Resolve withheld F-factors before period close",
            "Each requested factor requires matching channels and bounded confidence limits",
        )],
        (CommitDisposition::RefuseForInvestigation, _) => vec![NextAction::new(
            "Investigate flagged gross-error suspects before attempting recon close",
            "INV-005 blocks sealing periods with Reject/RefuseForInvestigation disposition (FMINE-REF-101)",
        )],
    };
    let mut env = Envelope::ok("recon run", payload, next);
    env.rendered_markdown = Some(markdown);
    env.no_claim = Some(POSTERIOR_NO_CLAIM);
    Ok(env)
}

pub(crate) fn execute_replay(dir: &Path, expected: Option<&str>) -> Envelope {
    let mut env =
        replay_inner(dir, expected).unwrap_or_else(|r| Envelope::refused(super::VERB, r, vec![]));
    env.no_claim = Some(
        "Replays the sealed calculation with the current evaluator. The recorded revision is metadata. Reviewer identity, site measurements and independent custody of the expected digest remain unverified.",
    );
    env
}

fn mismatch(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::DigestMismatch505, detail)
}

fn bundle_member(dir: &Path, name: &str) -> Result<PathBuf, Refusal> {
    let path = dir.join(name);
    let metadata = path.symlink_metadata().map_err(|e| {
        input_err(format!(
            "cannot read close member '{}': {e}",
            path.display()
        ))
    })?;
    if metadata.is_symlink() {
        return Err(mismatch(format!(
            "expected a local close member at '{}'",
            path.display()
        )));
    }
    Ok(path)
}

fn replay_inner(dir: &Path, expected: Option<&str>) -> Result<Envelope, Refusal> {
    if expected.is_some_and(|pin| !is_ascii_hex_64(pin)) {
        return Err(mismatch(
            "--expected-cert-digest requires the 64 hexadecimal digits of fmt_cert_digest",
        ));
    }
    // RCRT v1 permits a 16 MiB body plus a fixed 82-byte frame and digest overhead.
    let (raw, _) = worksheet_input::read_bytes(
        &bundle_member(dir, "recon_certificate.rcrt")?,
        "RCRT",
        16 * 1024 * 1024 + 82,
    )?;
    let cert = ReconciliationCertificate::from_bytes(&raw)
        .map_err(|e| mismatch(format!("invalid RCRT: {e}")))?;
    let [input] = cert.inputs.as_slice() else {
        return Err(mismatch(
            "a posterior close must have exactly one worksheet",
        ));
    };
    // Only the close writer's derived filename may be resolved under inputs/.
    let locator = worksheet_locator(&cert.site_id, &cert.period_id);
    if input.role != "worksheet" || input.locator != locator {
        return Err(mismatch(
            "RCRT input does not match the site and period worksheet locator",
        ));
    }
    let fmt = cert.to_fmt_cert_1().map_err(|e| mismatch(e.to_string()))?;
    let (fmt_bytes, _) = worksheet_input::read_bytes(
        &bundle_member(dir, "recon_certificate.cert")?,
        "FMT-CERT-1",
        1024 * 1024,
    )?;
    if fmt.to_bytes().map_err(|e| mismatch(e.to_string()))? != fmt_bytes {
        return Err(mismatch(
            "FMT-CERT-1 does not match the supplied RCRT and input closure",
        ));
    }
    let digest = fmt.certificate_digest.to_hex();
    if expected.is_some_and(|pin| !pin.eq_ignore_ascii_case(&digest)) {
        return Err(mismatch(format!(
            "expected a different close, supplied fmt_cert_digest is {digest}"
        )));
    }
    let copied = bundle_member(&bundle_member(dir, "inputs")?, &locator)?;
    let (text, anchor) =
        worksheet_input::read(&copied, "posterior close worksheet", MAX_WORKSHEET_BYTES)?;
    if anchor.artifact_sha256 != input.sha256.0 {
        return Err(mismatch(
            "copied worksheet SHA-256 differs from the sealed input",
        ));
    }

    // Refit from the input. No sealed estimate, chosen campaign or displayed report
    // participates in this calculation. The reviewer saw the draft digest.
    let eval = evaluate_posterior(&text, input.sha256, Some(&cert.code_revision))?;
    let target = eval.close_target()?;
    if let AttestationStatus::ReviewedAgainst {
        reviewer_role,
        against_digest_hex,
    } = &cert.attestation
    {
        validate_reviewer_role(reviewer_role)?;
        if against_digest_hex != target {
            return Err(mismatch(
                "recorded review does not match the recomputed draft digest",
            ));
        }
    }
    let rebuilt = eval.build_certificate(cert.attestation.clone(), true)?;
    if rebuilt.to_bytes() != raw {
        return Err(mismatch(
            "intact certificate and inputs, but the recalculated close differs from the sealed RCRT",
        ));
    }
    let core = posterior_core_json(&eval, &worksheet_input::source_json(&anchor, text.len()));
    let pin = if expected.is_some() {
        "matched"
    } else {
        "not_supplied"
    };
    let payload = format!(
        r#"{{"schema":"fmine.recon-replay-result.v1",{core},"replay":{{"integrity":"verified","calculation":"reproduced","expected_cert_digest":"{pin}","fmt_cert_digest":"{digest}","payload_sha256":"{}","replay_digest_blake3":"{}","recorded_code_revision":{},"attestation":{},"reviewer_identity_verified":false}}}}"#,
        rebuilt.payload_sha256.to_hex(),
        rebuilt.replay_digest_blake3.to_hex(),
        quote(&rebuilt.code_revision),
        attestation_json(&rebuilt.attestation),
    );
    let binding = if expected.is_some() {
        "The supplied certificate digest matched."
    } else {
        "No independent certificate digest was supplied."
    };
    let heading = format!(
        "Touchstone close replay\n\nRecomputed from the copied worksheet. Both certificate records match. {binding} Reviewer identity remains unverified.\n\nFMT-CERT-1 digest `{digest}`"
    );
    let mut env = Envelope::ok(super::VERB, payload, vec![]);
    env.rendered_markdown = Some(render_markdown(&eval, &anchor, Some(&rebuilt), &heading));
    Ok(env)
}

pub fn execute_close(cmd: &CloseCommand, root: &Path) -> Envelope {
    let result = close_inner(cmd, root);
    let mut env = result.unwrap_or_else(|r| Envelope::refused(CLOSE_VERB, r, vec![]));
    env.no_claim = Some(POSTERIOR_NO_CLAIM);
    env
}

fn close_inner(cmd: &CloseCommand, root: &Path) -> Result<Envelope, Refusal> {
    let input_abs = root.join(&cmd.input);
    let (text, anchor) = worksheet_input::read(
        &input_abs,
        "posterior reconciliation close",
        MAX_WORKSHEET_BYTES,
    )?;
    let raw_bytes = fs::read(&input_abs).map_err(|e| {
        input_err(format!(
            "cannot re-read input worksheet '{}': {e}",
            input_abs.display()
        ))
    })?;
    let raw_sha = sha256(&raw_bytes);
    if raw_sha.0 != anchor.artifact_sha256 {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            "input worksheet changed during reconciliation close read",
        ));
    }

    let eval = evaluate_posterior(&text, raw_sha, cmd.code_revision.as_deref())?;

    // Hard gate INV-005: refuse commit if gross error rejected — write ZERO files.
    let review_target = eval.close_target()?;

    // Hard attestation gate (§20.9, INV-002): verify reviewer against exact draft digest unless --allow-draft.
    let attestation = if cmd.allow_draft {
        if cmd.reviewer_role.is_some() || cmd.against_digest.is_some() {
            return Err(domain_err(
                "--allow-draft cannot be combined with --reviewer-role or --against-digest",
            ));
        }
        AttestationStatus::DraftUnreviewed
    } else {
        let Some(role) = cmd.reviewer_role.as_deref() else {
            return Err(domain_err(
                "committed close requires --reviewer-role and --against-digest (or explicit --allow-draft)",
            ));
        };
        let Some(against) = cmd.against_digest.as_deref() else {
            return Err(domain_err(
                "committed close requires --against-digest matching `fmine recon run` review_target_digest",
            ));
        };
        validate_reviewer_role(role)?;
        if !is_ascii_hex_64(against) {
            return Err(Refusal::new(
                RefusalCode::DigestMismatch505,
                format!("--against-digest '{against}' must be a 64-character hex BLAKE3 digest"),
            ));
        }
        if !against.eq_ignore_ascii_case(review_target) {
            return Err(Refusal::new(
                RefusalCode::DigestMismatch505,
                format!(
                    "--against-digest '{against}' does not match current run review_target_digest '{}'; re-review `fmine recon run` output before closing",
                    review_target
                ),
            ));
        }
        AttestationStatus::ReviewedAgainst {
            reviewer_role: role.to_string(),
            against_digest_hex: review_target.to_owned(),
        }
    };

    let cert = eval.build_certificate(attestation, true)?;
    let fmt_cert = cert.to_fmt_cert_1().map_err(|e| e.to_refusal())?;
    let rcrt_bytes = cert.to_bytes();
    let fmt_bytes = fmt_cert
        .to_bytes()
        .map_err(|e| domain_err(format!("FMT-CERT-1 encode failed: {e}")))?;

    let out_dir = root.join(&cmd.out_dir);
    let rcrt_path = out_dir.join("recon_certificate.rcrt");
    let cert_path = out_dir.join("recon_certificate.cert");
    let md_path = out_dir.join("recon_certificate.md");
    let inputs_dir = out_dir.join("inputs");
    let input_copy_path = inputs_dir.join(&eval.input_locator);

    if rcrt_path.exists() || cert_path.exists() || md_path.exists() || input_copy_path.exists() {
        return Err(input_err(format!(
            "refusing to overwrite existing reconciliation certificate artifacts in '{}' (append-only close)",
            out_dir.display()
        )));
    }

    fs::create_dir_all(&inputs_dir).map_err(|e| {
        input_err(format!(
            "cannot create close output directory '{}': {e}",
            inputs_dir.display()
        ))
    })?;
    fs::write(&input_copy_path, &raw_bytes).map_err(|e| {
        input_err(format!(
            "cannot write input closure copy '{}': {e}",
            input_copy_path.display()
        ))
    })?;
    fs::write(&rcrt_path, &rcrt_bytes).map_err(|e| {
        input_err(format!(
            "cannot write RCRT certificate '{}': {e}",
            rcrt_path.display()
        ))
    })?;
    fs::write(&cert_path, &fmt_bytes).map_err(|e| {
        input_err(format!(
            "cannot write FMT-CERT-1 certificate '{}': {e}",
            cert_path.display()
        ))
    })?;
    let markdown = render_markdown(
        &eval,
        &anchor,
        Some(&cert),
        "Touchstone Reconciliation Close Certificate",
    );
    fs::write(&md_path, &markdown).map_err(|e| {
        input_err(format!(
            "cannot write Markdown summary '{}': {e}",
            md_path.display()
        ))
    })?;

    let verify_cmd = format!(
        "fmine-verify cert {} --inputs-dir {}",
        command_word(&cert_path.to_string_lossy()),
        command_word(&inputs_dir.to_string_lossy())
    );
    let att_json = attestation_json(&cert.attestation);
    let replay_cmd = format!(
        "fmine recon run --replay-close {} --expected-cert-digest {}",
        command_word(&out_dir.to_string_lossy()),
        fmt_cert.certificate_digest.to_hex()
    );
    let source_json = worksheet_input::source_json(&anchor, text.len());
    let core = posterior_core_json(&eval, &source_json);
    let payload = format!(
        "{{\"schema\":\"fmine.recon-close-result.v1\",{core},\"certificate\":{{\"rcrt_path\":{},\"fmt_cert_path\":{},\"inputs_dir\":{},\"markdown_path\":{},\"payload_sha256\":{},\"replay_digest_blake3\":{},\"fmt_cert_digest\":{},\"attestation\":{att_json},\"verify_command\":{}}}}}",
        quote(&rcrt_path.display().to_string()),
        quote(&cert_path.display().to_string()),
        quote(&inputs_dir.display().to_string()),
        quote(&md_path.display().to_string()),
        quote(&cert.payload_sha256.to_hex()),
        quote(&cert.replay_digest_blake3.to_hex()),
        quote(&fmt_cert.certificate_digest.to_hex()),
        quote(&verify_cmd),
    );
    let mut env = Envelope::ok(
        CLOSE_VERB,
        payload,
        vec![
            NextAction::new(
                verify_cmd,
                "Verify sealed FMT-CERT-1 certificate and input closure offline with fmine-verify",
            ),
            NextAction::new(
                replay_cmd,
                "Recompute this close from the copied worksheet and compare both records",
            ),
        ],
    );
    env.rendered_markdown = Some(markdown);
    Ok(env)
}
