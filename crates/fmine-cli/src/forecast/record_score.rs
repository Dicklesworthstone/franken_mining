//! DESIGN (BD-076): score the exact FMREC1 record under its previously stamped rules. The receipt trust
//! roots are an explicit caller input; source availability uses frozen retrieval times and registered
//! publication dates, with a labelled retrieval fallback, rather than an implicit host clock.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Read;
use std::path::{Path, PathBuf};

use fmine_calib::record::{self, ForecastRow, RecordManifest, RecordRules, parse_hex32, parse_utc};
use fmine_core::hash::{Digest32, sha256};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_io::forecast::timestamp::{
    VerifiedTimestamp, receipt_entry_exists, record_intermediates_path, record_receipt_name,
    verify_rfc3161_with_intermediates,
};

use crate::{Envelope, NextAction, OutputFormat};

use super::{invalid, js, record_sources};

const VERB: &str = "forecast record score";
const SCHEMA: &str = "fmine.forecast-record-assessment.v1";
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const NO_CLAIM: &str = "Descriptive scores of a frozen supplied forecast record under its registered rules. RFC 3161 signatures are checked against caller-selected trust roots; this does not establish forecasting skill, independently authenticate issuer statements, or issue a new forecast. From public filings; no affiliation implied.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub record: PathBuf,
    pub as_of: String,
    pub tsa_roots: PathBuf,
}

pub(crate) fn parse(
    args: &[String],
    default_root: &Path,
) -> Result<(Command, OutputFormat, PathBuf), String> {
    let mut values = BTreeMap::new();
    let mut words = Vec::new();
    let mut json = false;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--json" if !json => json = true,
            "--record" | "--as-of" | "--tsa-roots" | "--workspace" | "--format" => {
                i += 1;
                let value = args.get(i).ok_or_else(|| format!("{arg} needs a value"))?;
                if value.is_empty()
                    || value.starts_with("--")
                    || value.chars().any(char::is_control)
                {
                    return Err(format!(
                        "{arg} needs a nonempty value without control characters"
                    ));
                }
                if values.insert(arg, value.as_str()).is_some() {
                    return Err(format!("duplicate option {arg}"));
                }
            }
            flag if flag.starts_with('-') => {
                return Err(format!("unknown or repeated option {flag}"));
            }
            word => words.push(word),
        }
        i += 1;
    }
    if words != ["forecast", "record", "score"] {
        return Err(format!("expected {VERB}"));
    }
    let required = |key| {
        values
            .get(key)
            .copied()
            .ok_or_else(|| format!("{VERB} requires {key}"))
    };
    let as_of = required("--as-of")?;
    if parse_utc(as_of).is_none() {
        return Err("--as-of requires YYYY-MM-DDTHH:MM:SSZ".into());
    }
    let format = match values.get("--format").copied() {
        None | Some("json") => OutputFormat::Json,
        Some("markdown" | "md") if !json => OutputFormat::Markdown,
        Some("markdown" | "md") => return Err("--json conflicts with Markdown format".into()),
        _ => return Err("--format requires json|markdown".into()),
    };
    let workspace = values
        .get("--workspace")
        .map_or_else(|| default_root.to_path_buf(), |path| PathBuf::from(*path));
    Ok((
        Command {
            record: PathBuf::from(required("--record")?),
            as_of: as_of.into(),
            tsa_roots: PathBuf::from(required("--tsa-roots")?),
        },
        format,
        workspace,
    ))
}

#[must_use]
pub fn execute(command: &Command, root: &Path) -> Envelope {
    let actions = vec![NextAction::new(
        "fmine robot-docs",
        "Read the frozen-record scoring command and its explicit source and time-proof requirements",
    )];
    match perform(command, root) {
        Ok((payload, markdown)) => {
            let mut envelope = Envelope::ok(VERB, payload, actions);
            envelope.no_claim = Some(NO_CLAIM);
            envelope.rendered_markdown = Some(markdown);
            envelope
        }
        Err(refusal) => Envelope::refused(VERB, refusal, actions),
    }
}

fn read(path: &Path) -> Result<Vec<u8>, Refusal> {
    let failure = |error: std::io::Error| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("forecast record {}: {error}", path.display()),
        )
    };
    let metadata = std::fs::metadata(path).map_err(failure)?;
    if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES {
        return Err(invalid(
            "forecast record inputs must be bounded regular files",
        ));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(failure)?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(failure)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(invalid("forecast record input grew beyond its byte limit"));
    }
    Ok(bytes)
}

fn text(bytes: &[u8]) -> Result<&str, Refusal> {
    std::str::from_utf8(bytes).map_err(|_| invalid("forecast record text must be UTF-8"))
}

fn checked_digest(path: &Path, expected: Digest32) -> Result<(), Refusal> {
    let bytes = read(path)?;
    let stored = text(&bytes)?.trim_end();
    if parse_hex32(stored) != Some(expected.0) {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            format!("{} differs from the exact record bytes", path.display()),
        ));
    }
    Ok(())
}

struct Loaded {
    rules: RecordRules,
    manifest: RecordManifest,
    forecasts: Vec<ForecastRow>,
    record_digest: Digest32,
    rules_digest: Digest32,
}

fn require_pre_outcome_proof(
    rules: &RecordRules,
    upper_utc: i64,
) -> Result<record::Quarter, Refusal> {
    let quarter = rules
        .outcome_quarter()
        .map_err(|e| invalid(e.to_string()))?;
    let end = quarter
        .end_utc()
        .ok_or_else(|| invalid("outcome quarter is outside the supported calendar"))?;
    if rules.is_post_quarter_nowcast() {
        if upper_utc < end || upper_utc > rules.dates.proof_by {
            return Err(Refusal::new(
                RefusalCode::LateRegistration206,
                "post-quarter nowcast proof must follow quarter end and meet its frozen deadline",
            ));
        }
        // Original-release publication bounds are checked by resolve_nowcast before source scoring.
        return Ok(quarter);
    }
    if upper_utc >= end {
        let quarterly = rules
            .targets
            .iter()
            .any(|t| t.outcome == record::Outcome::QuarterQtd);
        return Err(Refusal::new(
            RefusalCode::LateRegistration206,
            if quarterly {
                "the complete external proof interval must precede the end of the scored quarter; post-quarter nowcasts are unsupported"
            } else {
                "the record's complete external proof interval must precede the end of the scored year"
            },
        ));
    }
    Ok(quarter)
}

fn load(dir: &Path) -> Result<Loaded, Refusal> {
    let rules_bytes = read(&dir.join("rules.toml"))?;
    let manifest_bytes = read(&dir.join("manifest.toml"))?;
    let forecasts_bytes = read(&dir.join("forecasts.csv"))?;
    let rules_text = text(&rules_bytes)?;
    if rules_text.lines().any(record::has_open_marker) {
        return Err(invalid("frozen rules contain an unresolved OPEN marker"));
    }
    let rules = record::parse_rules(rules_text).map_err(|e| invalid(e.to_string()))?;
    let manifest =
        record::parse_manifest(text(&manifest_bytes)?).map_err(|e| invalid(e.to_string()))?;
    let forecasts =
        record::parse_forecasts(&forecasts_bytes, &rules).map_err(|e| invalid(e.to_string()))?;
    let rules_digest = record::rules_digest(&rules_bytes);
    let record_digest = record::record_digest(&manifest_bytes, &forecasts_bytes);
    if manifest.record_id != rules.record_id || manifest.rules_sha256 != rules_digest.0 {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            "the record manifest does not bind these exact rules and record id",
        ));
    }
    checked_digest(&dir.join("rules.sha256"), rules_digest)?;
    checked_digest(&dir.join("record.sha256"), record_digest)?;
    Ok(Loaded {
        rules,
        manifest,
        forecasts,
        record_digest,
        rules_digest,
    })
}

fn proof_json(proof: &VerifiedTimestamp) -> String {
    format!(
        "{{\"kind\":\"rfc3161\",\"verification\":\"signature_and_time_against_explicit_roots\",\"lower_utc\":{},\"upper_utc\":{},\"receipt_sha256\":{},\"trust_roots_sha256\":{}}}",
        js(&record::format_utc(proof.times.lower_utc)),
        js(&record::format_utc(proof.times.upper_utc)),
        js(&proof.receipt_sha256.to_hex()),
        js(&proof.trust_roots_sha256.to_hex()),
    )
}

/// DESIGN. Keep the canonical rules proof when it establishes precedence under the selected roots.
/// A verifiable alternate may establish that same frozen rules digest when the canonical one cannot.
fn verify_rules_timestamp(
    dir: &Path,
    roots: &Path,
    digest: Digest32,
    intermediates: Option<&Path>,
    record_lower_utc: i64,
) -> Result<VerifiedTimestamp, Refusal> {
    let canonical = dir.join("rules.tsr");
    let alternate = dir.join("rules.freetsa.tsr");
    let primary = verify_rfc3161_with_intermediates(&canonical, roots, digest, intermediates);
    if primary
        .as_ref()
        .is_ok_and(|proof| proof.times.upper_utc < record_lower_utc)
        || !receipt_entry_exists(&alternate)?
    {
        return primary;
    }

    match verify_rfc3161_with_intermediates(&alternate, roots, digest, intermediates) {
        Ok(proof) if primary.is_err() || proof.times.upper_utc < record_lower_utc => Ok(proof),
        Err(error) if !receipt_entry_exists(&canonical)? => Err(error),
        _ => primary,
    }
}

fn perform(command: &Command, root: &Path) -> Result<(String, String), Refusal> {
    let as_of =
        parse_utc(&command.as_of).ok_or_else(|| invalid("invalid assessment information cut"))?;
    let dir = root.join(&command.record);
    let loaded = load(&dir)?;
    let roots = root.join(&command.tsa_roots);
    let intermediates = record_intermediates_path(&dir)?;
    let record_proof = verify_rfc3161_with_intermediates(
        &dir.join(record_receipt_name(&dir)?),
        &roots,
        loaded.record_digest,
        intermediates.as_deref(),
    )?;
    let rules_proof = verify_rules_timestamp(
        &dir,
        &roots,
        loaded.rules_digest,
        intermediates.as_deref(),
        record_proof.times.lower_utc,
    )?;
    if rules_proof.trust_roots_sha256 != record_proof.trust_roots_sha256 {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            "timestamp trust roots changed during verification",
        ));
    }
    if rules_proof.times.upper_utc >= record_proof.times.lower_utc {
        return Err(Refusal::new(
            RefusalCode::LateRegistration206,
            "the rules' complete proof interval must precede the record's proof interval",
        ));
    }
    if record_proof.times.upper_utc > as_of {
        return Err(Refusal::new(
            RefusalCode::AssayLookahead108,
            "the frozen record was not yet time-proved at this assessment cut",
        ));
    }
    let findings = record::validate(
        &loaded.manifest,
        &[],
        Some(record_proof.times),
        loaded.rules.dates,
    );
    if !findings.is_empty() {
        return Err(invalid(
            findings
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; "),
        ));
    }
    require_pre_outcome_proof(&loaded.rules, record_proof.times.upper_utc)?;
    let post_quarter = loaded.rules.is_post_quarter_nowcast();
    let resolved = if post_quarter {
        record_sources::resolve_nowcast(
            root,
            &loaded.rules,
            &loaded.manifest,
            as_of,
            record_proof.times.upper_utc,
        )?
    } else {
        record_sources::resolve(root, &loaded.rules, &loaded.manifest, as_of)?
    };
    let assessment = record::scoring::paired::assess(
        &loaded.rules,
        &loaded.forecasts,
        &resolved.outcomes,
        &resolved.baselines,
    )?;
    let horizon = if loaded
        .rules
        .targets
        .iter()
        .any(|t| t.outcome.is_quarterly())
    {
        format!(
            ",\"outcome_quarter\":{}",
            js(&resolved.outcome_quarter.to_string())
        )
    } else {
        String::new()
    };
    let horizon = if post_quarter {
        format!(
            "{horizon},\"timing_mode\":\"post_quarter_prepublication\",\"score_population\":\"post_quarter_nowcasts_only\""
        )
    } else {
        horizon
    };
    let body = format!(
        "\"schema\":{schema},\"lane\":{lane},\"gate_eligible\":false,\"record_id\":{id},\"label\":{label},\"contact\":{contact},\"author_attestation\":{attestation},\"information_cutoff_utc\":{cut},\"as_of\":{as_of},\"outcome_year\":{year}{horizon},\"record_sha256\":{record_digest},\"rules_sha256\":{rules_digest},\"rules_timestamp\":{rules_proof},\"record_timestamp\":{record_proof},\"source_availability_basis\":\"frozen_manifest_and_registered_publication_or_retrieval_bound\",\"scores\":{scores},\"evidence\":{evidence}",
        schema = js(if post_quarter {
            "fmine.forecast-record-nowcast-assessment.v1"
        } else {
            SCHEMA
        }),
        lane = js(if resolved.synthetic {
            "synthetic"
        } else {
            "public"
        }),
        id = js(&loaded.manifest.record_id),
        label = js(loaded.manifest.label.as_str()),
        contact = js(match loaded.manifest.contact {
            record::Contact::PreContact => "pre-contact",
            record::Contact::PostContact => "post-contact",
        }),
        attestation = js(&loaded.manifest.attestation),
        cut = js(&record::format_utc(loaded.manifest.information_cutoff_utc)),
        as_of = js(&command.as_of),
        year = resolved.outcome_quarter.year,
        record_digest = js(&loaded.record_digest.to_hex()),
        rules_digest = js(&loaded.rules_digest.to_hex()),
        rules_proof = proof_json(&rules_proof),
        record_proof = proof_json(&record_proof),
        scores = assessment.to_json(),
        evidence = resolved.evidence_json,
    );
    let digest = sha256(format!("{{{body}}}").as_bytes());
    let payload = format!("{{{body},\"digest\":{}}}", js(&digest.to_hex()));
    let markdown = format!(
        "# {}\n\nRecord: {}. Label: {}. Evidence as of {}.\n\nRecord SHA-256: `{}`. Assessment SHA-256: `{}`.\n\nBoth RFC 3161 receipts verify against the explicitly selected trust roots; the rules precede the record.\n\n{}\n\n{}\n\n{}\n",
        if post_quarter {
            "Frozen post-quarter nowcast assessment"
        } else {
            "Frozen forecast record assessment"
        },
        markdown_text(&loaded.manifest.record_id),
        loaded.manifest.label.as_str(),
        command.as_of,
        loaded.record_digest.to_hex(),
        digest.to_hex(),
        scores_markdown(&assessment, &loaded.rules),
        resolved.evidence_markdown,
        NO_CLAIM,
    );
    Ok((payload, markdown))
}

fn markdown_text(value: &str) -> String {
    value
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .replace('\\', "\\\\")
        .replace(['`', '*', '_', '[', ']', '<', '>'], " ")
        .replace('|', "\\|")
}

fn rational(value: record::Rat) -> String {
    if value.den() == 1 {
        value.num().to_string()
    } else {
        format!("{}/{}", value.num(), value.den())
    }
}

fn scores_markdown(
    scores: &record::scoring::paired::RecordAssessment,
    rules: &RecordRules,
) -> String {
    use record::scoring::paired::Availability;
    let value = |v: Option<record::Rat>| v.map_or_else(|| "unavailable".into(), rational);
    let pair = |lo, hi| format!("[{}, {}]", rational(lo), rational(hi));
    let bounds = |v: fmine_numerics::exact_feas::Interval| pair(v.lo, v.hi);
    let unavailable = |reason: &str| format!("unavailable: {}", markdown_text(reason));
    let mut out = format!(
        "Calibration status: {}. Interval-score alpha: {}. Binomial reference coverage level: {}. All fractions are exact.\n\nPaired means use the same sites with an outcome, a forecast and every registered baseline. Issuer-guidance bounds carry no inferred nominal probability. Completion bounds concern unresolved members; they are not confidence intervals. Effective sample ranges are sensitivity to the frozen correlation range, not estimated dependence.\n",
        if scores.targets.iter().any(|t| t.n_resolved > 0) {
            "descriptive"
        } else {
            "unscored"
        },
        rational(scores.alpha),
        rational(scores.coverage_level),
    );
    let _ = writeln!(out, "\n{}", record::scoring::paired::CP_ASSUMPTION);
    for target in &scores.targets {
        let _ = writeln!(out, "\n## {}\n", markdown_text(&target.target));
        if let Some((declared, metric)) = rules
            .targets
            .iter()
            .find(|declared| declared.id == target.target)
            .and_then(|declared| {
                record::TargetMetric::from_target(declared).map(|metric| (declared, metric))
            })
        {
            // These code spans contain only the exact supported field and its static unit.
            let _ = writeln!(
                out,
                "Metric: `{}`. Unit: `{}`. Outcomes, forecast and baseline bounds, interval scores and score differences use this unit.\n",
                declared.field,
                metric.unit(),
            );
        }
        let _ = writeln!(
            out,
            "{} declared sites; {} frozen live members; {} frozen not-published sites; {} resolved; {} unresolved live members; {} paired comparisons.\n\n| Method | Scored / live | Mean interval score | Paired mean |\n|---|---:|---:|---:|",
            target.n_members,
            target.n_live,
            target.n_not_published,
            target.n_resolved,
            target.n_unresolved,
            target.n_paired,
        );
        for method in &target.methods {
            let _ = writeln!(
                out,
                "| {} | {} / {} | {} | {} |",
                markdown_text(&method.method),
                method.n_scored,
                target.n_live,
                value(method.mean_interval_score),
                value(method.paired_mean_interval_score)
            );
        }
        let _ = writeln!(
            out,
            "\nPaired mean differences: forecast minus issuer guidance {}; forecast minus persistence {}. Negative differences favor the forecast under the frozen loss, without establishing skill.\n",
            value(target.forecast_minus_issuer_guidance),
            value(target.forecast_minus_run_rate_persistence),
        );
        out.push_str("\nEach baseline below uses all live sites with both scores for that baseline. Site counts compare the forecast interval score with the baseline score.\n\n| Baseline | Matched / live | Mean forecast minus baseline | Lower | Equal | Higher |\n|---|---:|---:|---:|---:|---:|\n");
        for comparison in &target.observed_comparisons {
            let _ = write!(
                out,
                "| {} | {} / {} | ",
                markdown_text(comparison.baseline),
                comparison.members.len(),
                target.n_live
            );
            match &comparison.scores {
                Ok(scores) => {
                    let _ = writeln!(
                        out,
                        "{} | {} | {} | {} |",
                        value(scores.mean_forecast_minus_baseline),
                        scores.forecast_lower,
                        scores.equal,
                        scores.forecast_higher
                    );
                }
                Err(error) => {
                    let _ = writeln!(
                        out,
                        "Refused ({}) | — | — | — |",
                        markdown_text(&error.to_string())
                    );
                }
            }
        }
        out.push('\n');
        for method in &target.methods {
            let _ = writeln!(
                out,
                "- {}: {} hits; observed coverage {}; whole-live-cohort coverage {}; iid binomial reference interval {}; effective sample range {}.",
                markdown_text(&method.method),
                method.n_inside,
                value(method.observed_coverage),
                method
                    .whole_cohort_coverage
                    .map_or_else(|| "unavailable".into(), bounds),
                method
                    .iid_reference_interval
                    .map_or_else(|| "unavailable".into(), bounds),
                bounds(method.effective_n),
            );
        }
        out.push_str("\nFrozen member inputs; bounds are [lower, upper]. The point is the registered forecast point.\n\n| Site | Frozen status | Outcome | Forecast point | Forecast bounds | Baseline bounds | Paired |\n|---|---|---:|---:|---|---|---|\n");
        for member in scores.members.iter().filter(|m| m.target == target.target) {
            let outcome = match &member.outcome {
                Availability::Available(v) => rational(*v),
                Availability::Unavailable(reason) => unavailable(reason),
            };
            let status = if member.status == record::SiteStatus::Live {
                "live"
            } else {
                "not published"
            };
            let (point, forecast) = member.forecast.as_ref().map_or_else(
                || ("not published".into(), "not published".into()),
                |f| (rational(f.point), pair(f.lo, f.hi)),
            );
            let baselines = member
                .baselines
                .iter()
                .map(|baseline| {
                    let bounds = match &baseline.value {
                        Availability::Available(v) => pair(v.lo, v.hi),
                        Availability::Unavailable(reason) => unavailable(reason),
                    };
                    format!("{}: {bounds}", markdown_text(&baseline.baseline))
                })
                .collect::<Vec<_>>()
                .join("; ");
            let _ = writeln!(
                out,
                "| {} | {status} | {outcome} | {point} | {forecast} | {baselines} | {} |",
                markdown_text(&member.site),
                if member.paired { "yes" } else { "no" },
            );
        }
    }
    out
}

include!("../../../xtask/testdata/forecast_record_score_controls.rs");
