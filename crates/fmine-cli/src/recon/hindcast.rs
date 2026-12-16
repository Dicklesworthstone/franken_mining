//! DESIGN (BD-161): rolling-origin reconciliation predictions and separately pinned outcome scores.
//! Determinism: DeterministicPerIsa
//! Exact source hashes accompany the historical forecast receipts.

mod input;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use fmine_calib::{gaussian_crps, gaussian_log_score, winkler_interval_score};
use fmine_claim::{AdditivityClass, Claim, Confidentiality, Representation, SpatialSupport};
use fmine_core::{Digest32, Encoder, anchor::SourceAnchor, blake3_hash, hash::sha256};
use fmine_evidence::{
    EpistemicStatus, EvidenceClass, KnowledgeState, KuKind, Refusal, RefusalCode,
};
use fmine_recon::bias::hindcast::{FrozenBiasForecast, freeze_rolling_origins};

use super::posterior::{domain_err, input_err};
use crate::worksheet_input::markdown_cell;
use crate::{Envelope, NextAction, journal_arguments, json_string as quote, worksheet_input};

pub(crate) const VERB: &str = "recon hindcast";
pub(crate) const USAGE: &str = "recon hindcast --input <worksheet.toml> [--outcomes <outcomes.toml> --against-digest <frozen-set-digest>]";
const MAX_BYTES: u64 = 4 * 1024 * 1024;
const NO_CLAIM: &str = "Retrospective conditional Gaussian bias predictions from declared histories, priors, error scales and ancestry. Supplied times and ledger anchors are not independently authenticated. Intervals remain uncalibrated; missing outcomes stay in the frozen population. No historical issuance, site parity, bias attribution, factor-multiplier authority or operational authorization is established.";
pub(crate) const ROBOT_DOCS_JSON: &str = r#"{"command":"recon hindcast --input <worksheet.toml> [--outcomes <outcomes.toml> --against-digest <frozen-set-digest>]","schema":"fmine.recon-hindcast.v1","outcome_schema":"fmine.recon-hindcast-outcomes.v1","examples":["tests/recon/hindcast.toml","tests/recon/hindcast_outcomes.toml"],"top_level":["case_id","target_unit","material_boundary","confidence_level","model_available_ns","model_recorded_ns","model_record_seq"],"tables":["group","node","observation","origin","dependency"],"units":["dimensionless_log_ratio","dimensionless_residual"],"time":"Nonnegative UTC Unix nanoseconds and single-cell declared commit sequences. Each origin supplies cut_ns and anchor_seq. Historical observations supply physical_start_ns, physical_end_ns, collection_ns, available_ns, recorded_ns and record_seq. Targets supply future physical bounds and target_available_ns, target_recorded_ns and target_record_seq.","model":"Existing hierarchical Gaussian partial pooling, refitted from the same declared prior at each origin. Linear operators use comma-separated node:coefficient terms; decimal values are quoted strings. Future noise is explicit and independent.","ancestry":"Optional comma-separated dependencies name [[dependency]] rows, whose own dependencies may be transitive; all selected model, target and observation ancestors must pass the historical cut. Each origin refits on the purged observation and ancestry store and checks the forecast digest and posterior before returning. Clocks and parent completeness remain declarations.","scores":"The frozen-set digest is checked before opening outcomes. Gaussian CRPS, negative log density and central-interval score compare the learned forecast and the fixed-prior baseline on the identical available outcomes; all missing outcomes remain visible.","limits":{"origins":128,"observations":4096,"parameters":128,"bytes":4194304},"authority":"Read-only, Assumed, Internal and uncalibrated. Does not register or externally timestamp a forecast, attest a site result, or apply a historical F-factor as a multiplier."}"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub input: PathBuf,
    pub outcomes: Option<PathBuf>,
    pub against_digest: Option<Digest32>,
}

pub fn parse(args: &[String]) -> Result<Command, String> {
    let (mut options, words) = journal_arguments(args, &[])?;
    let input = options
        .remove("--input")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| USAGE.to_owned())?;
    let outcomes = options.remove("--outcomes").map(PathBuf::from);
    let against_digest = options
        .remove("--against-digest")
        .map(|s| {
            fmine_calib::record::parse_hex32(&s)
                .map(Digest32)
                .ok_or_else(|| {
                    "--against-digest requires 64 lowercase hexadecimal characters".to_owned()
                })
        })
        .transpose()?;
    if words != ["recon", "hindcast"]
        || !options.is_empty()
        || outcomes.is_some() != against_digest.is_some()
    {
        return Err(USAGE.to_owned());
    }
    Ok(Command {
        input: PathBuf::from(input),
        outcomes,
        against_digest,
    })
}

fn set_digest(input: &input::Input, forecasts: &[FrozenBiasForecast]) -> Digest32 {
    let mut encoder = Encoder::new_frame(*b"RHST", 1);
    for text in [&input.case_id, &input.target_unit, &input.material_boundary] {
        encoder.put_str(text);
    }
    encoder.put_u32(forecasts.len() as u32);
    for forecast in forecasts {
        encoder.put_fixed(&forecast.digest.0);
    }
    blake3_hash(&encoder.finish())
}

struct Scores {
    crps: f64,
    negative_log_density: f64,
    interval: f64,
    covered: bool,
}

impl Scores {
    fn calculate(forecast: &FrozenBiasForecast, value: f64, prior: bool) -> Result<Self, Refusal> {
        let (mean, sd, lo, hi) = if prior {
            (
                forecast.prior_mean.value(),
                forecast.prior_standard_deviation.value(),
                forecast.prior_lower.value(),
                forecast.prior_upper.value(),
            )
        } else {
            (
                forecast.mean.value(),
                forecast.standard_deviation.value(),
                forecast.lower.value(),
                forecast.upper.value(),
            )
        };
        let failure = |error| domain_err(format!("{} score: {error}", forecast.origin_id));
        Ok(Self {
            crps: gaussian_crps(mean, sd, value).map_err(failure)?.value(),
            negative_log_density: gaussian_log_score(mean, sd, value)
                .map_err(failure)?
                .value(),
            interval: winkler_interval_score(
                lo,
                hi,
                1.0 - forecast.confidence_level.value(),
                value,
            )
            .map_err(failure)?
            .value(),
            covered: value >= lo && value <= hi,
        })
    }

    fn json(&self) -> String {
        format!(
            "{{\"crps\":{},\"negative_log_density\":{},\"interval_score\":{},\"covered\":{}}}",
            self.crps, self.negative_log_density, self.interval, self.covered
        )
    }
}

fn forecast_claim(f: &FrozenBiasForecast, source: &SourceAnchor) -> String {
    Claim::new(
        "reconciliation.rolling-bias-prediction/1",
        (),
        &f.digest.to_hex(),
        Representation::Gaussian {
            mean: f.mean.value(),
            std_dev: f.standard_deviation.value(),
        },
        SpatialSupport::PeriodAggregate,
        AdditivityClass::NonAdditive,
        EvidenceClass::Assumed,
        EpistemicStatus::KnownUnknown(KuKind::Parametric),
        KnowledgeState::Estimated,
        Confidentiality::internal(),
        Vec::new(),
        Vec::new(),
        vec![source.clone()],
    )
    .claim_id
    .to_string()
}

fn render(
    input: &input::Input,
    forecasts: &[FrozenBiasForecast],
    source: &SourceAnchor,
    source_bytes: usize,
    outcomes: &BTreeMap<String, input::Outcome>,
    outcome_source: Option<(&SourceAnchor, usize)>,
    digest: Digest32,
) -> Result<Envelope, Refusal> {
    let mut rows = Vec::new();
    let mut markdown = format!(
        "# Reconciliation hindcast: {}\n\n{} origins; target unit `{}`; material boundary {}.\n\nFrozen-set digest `{digest}`.\n\n",
        markdown_cell(&input.case_id),
        forecasts.len(),
        markdown_cell(&input.target_unit),
        markdown_cell(&input.material_boundary)
    );
    markdown.push_str("Each origin refits the declared prior using only physically historical, available and committed observations. Refitting each origin after removing withheld observations and unrelated ancestry reproduced its forecast digest and posterior. Predictive uncertainty includes parameter uncertainty and declared future observation noise.\n\n");
    markdown.push_str(&format!(
        "Nominal interval probability {}. A hit means the outcome fell inside the interval, including its endpoints. Lower CRPS is better.\n\n",
        input.model.confidence_level.value()
    ));
    markdown.push_str("| Origin | Available observations | Mean | Learned interval | Prior interval | Outcome | Learned CRPS | Prior CRPS |\n|---|---:|---:|---|---|---:|---:|---:|\n");
    let mut paired = 0;
    let mut sums = [0.0_f64; 2];
    let mut coverage = [0_usize; 2];
    for f in forecasts {
        let (score_json, outcome_text, learned_text, prior_text, hits) = if let Some(outcome) =
            outcomes.get(&f.origin_id)
        {
            let learned = Scores::calculate(f, outcome.value, false)?;
            let prior = Scores::calculate(f, outcome.value, true)?;
            paired += 1;
            // Dividing before summation avoids overflowing a finite mean of positive CRPS values.
            sums[0] += learned.crps / outcomes.len() as f64;
            sums[1] += prior.crps / outcomes.len() as f64;
            coverage[0] += usize::from(learned.covered);
            coverage[1] += usize::from(prior.covered);
            (
                format!(
                    "{{\"status\":\"scored\",\"value\":{},\"available_ns\":{},\"learned\":{},\"prior\":{}}}",
                    outcome.value,
                    outcome.available_ns,
                    learned.json(),
                    prior.json()
                ),
                outcome.value.to_string(),
                learned.crps.to_string(),
                prior.crps.to_string(),
                [learned.covered, prior.covered].map(|hit| if hit { " hit" } else { " miss" }),
            )
        } else {
            (
                "{\"status\":\"unresolved\"}".to_owned(),
                "unresolved".into(),
                "—".into(),
                "—".into(),
                ["", ""],
            )
        };
        let admitted = f
            .admitted_observations
            .iter()
            .map(|o| {
                format!(
                    "{{\"id\":{},\"root\":{},\"cone_digest\":{}}}",
                    quote(&o.label),
                    quote(&o.root.to_string()),
                    quote(&o.cone_digest.to_hex())
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        rows.push(format!(concat!("{{\"origin_id\":{},\"target_id\":{},\"cut_ns\":{},\"physical_start_ns\":{},\"physical_end_ns\":{},",
            "\"forecast_digest\":{},\"claim_id\":{},\"mean\":{},\"standard_deviation\":{},\"parameter_variance\":{},\"observation_variance\":{},",
            "\"lower\":{},\"upper\":{},\"confidence_level\":{},\"prior\":{{\"mean\":{},\"standard_deviation\":{},\"lower\":{},\"upper\":{}}},",
            "\"admitted_observations\":[{}],\"withheld_observations\":{},\"requires_investigation_case\":{},\"outcome\":{}}}"),
            quote(&f.origin_id), quote(&f.target_id), f.origin_cut_ns, f.physical_window.start_ns, f.physical_window.end_ns,
            quote(&f.digest.to_hex()), quote(&forecast_claim(f, source)), f.mean.value(), f.standard_deviation.value(), f.parameter_variance.value(),
            f.observation_variance.value(), f.lower.value(), f.upper.value(), f.confidence_level.value(), f.prior_mean.value(), f.prior_standard_deviation.value(), f.prior_lower.value(), f.prior_upper.value(),
            admitted, f.withheld_observations, f.posterior.update_event.requires_investigation_case, score_json));
        markdown.push_str(&format!(
            "| {} | {} | {} | [{}, {}]{} | [{}, {}]{} | {} | {} | {} |\n",
            markdown_cell(&f.origin_id),
            f.admitted_observations.len(),
            f.mean.value(),
            f.lower.value(),
            f.upper.value(),
            hits[0],
            f.prior_lower.value(),
            f.prior_upper.value(),
            hits[1],
            outcome_text,
            learned_text,
            prior_text
        ));
    }
    if sums.iter().any(|v| !v.is_finite()) {
        return Err(domain_err("aggregate CRPS overflow"));
    }
    let averages = if paired == 0 {
        ["null".into(), "null".into()]
    } else {
        sums.map(|v| v.to_string())
    };
    let summary = format!(
        "{{\"population\":{},\"paired_outcomes\":{paired},\"unresolved\":{},\"learned_mean_crps\":{},\"prior_mean_crps\":{},\"learned_covered\":{},\"prior_covered\":{},\"skill_claim\":false}}",
        forecasts.len(),
        forecasts.len() - paired,
        averages[0],
        averages[1],
        coverage[0],
        coverage[1]
    );
    markdown.push_str(&format!(
        "\nScored {paired} of {} frozen origins against the same outcomes for both forecasts. The full population includes {} unresolved.\n\n",
        forecasts.len(),
        forecasts.len() - paired
    ));
    if paired == 0 {
        markdown
            .push_str("Coverage and mean CRPS are unavailable until outcomes are supplied.\n\n");
    } else {
        markdown.push_str(&format!(
            "| Forecast | Outcomes inside interval | Mean CRPS |\n|---|---:|---:|\n| Learned | {} of {paired} | {} |\n| Prior | {} of {paired} | {} |\n\n",
            coverage[0], averages[0], coverage[1], averages[1]
        ));
        markdown.push_str(&format!(
            "A single additional hit at this sample size changes the covered fraction by 1/{paired}. Small samples can give a misleading impression of accuracy. These results establish neither calibration nor predictive skill.\n\n"
        ));
    }
    for f in forecasts {
        markdown.push_str(&format!("- **{}**: cut {} ns, future support [{}, {}) ns; forecast `{}`; admitted [{}]; {} withheld.\n",
            markdown_cell(&f.origin_id), f.origin_cut_ns, f.physical_window.start_ns, f.physical_window.end_ns, f.digest,
            f.admitted_observations.iter().map(|o| markdown_cell(&o.label)).collect::<Vec<_>>().join(", "), f.withheld_observations));
    }
    markdown.push_str(&format!(
        "\nWorksheet {} (SHA-256 `{}`).\n",
        markdown_cell(&source.artifact_path),
        Digest32(source.artifact_sha256)
    ));
    if let Some((source, _)) = outcome_source {
        markdown.push_str(&format!(
            "Outcome worksheet {} (SHA-256 `{}`).\n",
            markdown_cell(&source.artifact_path),
            Digest32(source.artifact_sha256)
        ));
    }
    markdown.push_str(&format!("\n{NO_CLAIM}\n"));
    let outcome_json = outcome_source.map_or_else(
        || "null".to_owned(),
        |(s, n)| worksheet_input::source_json(s, n),
    );
    let payload = format!(
        concat!(
            "{{\"schema\":\"fmine.recon-hindcast-result.v1\",\"case_id\":{},\"target_unit\":{},\"material_boundary\":{},",
            "\"source\":{},\"outcome_source\":{},\"frozen_set_digest\":{},\"evidence\":\"assumed\",\"confidentiality\":\"internal\",",
            "\"uncalibrated\":true,\"issued\":false,\"generator_replay\":\"matched_on_purged_inputs\",\"forecast_identity\":\"admitted inputs only; source SHA and Claim identities describe the current supplied file\",",
            "\"forecasts\":[{}],\"summary\":{}}}"
        ),
        quote(&input.case_id),
        quote(&input.target_unit),
        quote(&input.material_boundary),
        worksheet_input::source_json(source, source_bytes),
        outcome_json,
        quote(&digest.to_hex()),
        rows.join(","),
        summary
    );
    let report_digest = sha256(payload.as_bytes());
    let mut envelope = Envelope::ok(
        VERB,
        payload,
        vec![NextAction::new(
            "fmine robot-docs",
            "inspect the declared hindcast inputs and separate scoring contract",
        )],
    );
    envelope.rendered_markdown = Some(format!("{markdown}\nReport SHA-256 `{report_digest}`.\n"));
    envelope.no_claim = Some(NO_CLAIM);
    Ok(envelope)
}

pub(crate) fn execute(command: &Command, root: &Path) -> Envelope {
    let run = || -> Result<Envelope, Refusal> {
        if command.outcomes.is_some() != command.against_digest.is_some() {
            return Err(input_err(
                "scoring requires both outcomes and a frozen-set digest",
            ));
        }
        let (text, source) = worksheet_input::read(
            &root.join(&command.input),
            "reconciliation hindcast worksheet",
            MAX_BYTES,
        )?;
        let input = input::parse(&text)?;
        let forecasts = freeze_rolling_origins(
            &input.model,
            &input.observations,
            &input.origins,
            &input.graph,
        )
        .map_err(|error| error.to_refusal())?;
        let digest = set_digest(&input, &forecasts);
        // DESIGN: a stale prior/model/operator/history pin fails before the outcome file is opened.
        if let Some(expected) = command.against_digest
            && expected != digest
        {
            return Err(Refusal::new(
                RefusalCode::FrozenRecordMutation507,
                format!("frozen hindcast set changed: expected {expected}, found {digest}"),
            ));
        }
        let supplied = command
            .outcomes
            .as_ref()
            .map(|path| worksheet_input::read(&root.join(path), "hindcast outcomes", MAX_BYTES))
            .transpose()?;
        let outcomes = match &supplied {
            Some((text, _)) => input::outcomes(text, &input)?,
            None => BTreeMap::new(),
        };
        render(
            &input,
            &forecasts,
            &source,
            text.len(),
            &outcomes,
            supplied.as_ref().map(|(t, s)| (s, t.len())),
            digest,
        )
    };
    run().unwrap_or_else(|error| {
        let mut envelope = Envelope::refused(VERB, error, Vec::new());
        envelope.no_claim = Some(NO_CLAIM);
        envelope
    })
}
