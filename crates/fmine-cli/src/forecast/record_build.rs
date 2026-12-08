//! DESIGN (BD-067/334): prepare a source-bound empirical candidate without issuing a forecast record.
//! The model and evidence cut are explicit; author attestations and external time proofs are never inferred.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Read;
use std::path::{Path, PathBuf};

use fmine_calib::record::candidate::{
    CHANGE_MODEL_ID, CandidateModel, CandidatePool, ChangeKind, ExcludedPair, MODEL_ID,
    SEASONAL_CHANGE_MODEL_ID, SEASONAL_MODEL_ID, SHRUNK_MODEL_ID,
};
use fmine_calib::record::{ForecastRow, Outcome, Rat, Target, format_utc, parse_hex32, parse_utc};
use fmine_core::hash::Digest32;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_public::forecast::{CandidateObservation, CandidateSource, PublicCandidate};
use fmine_registry::sources::retrieval_upper;

use crate::{Envelope, NextAction, OutputFormat, json_string as js};

pub const USAGE: &str = "forecast record build --rules <rules.toml> --model pooled-quarterly-ratio-empirical-v1|seasonal-quarterly-ratio-empirical-v1|pooled-quarterly-change-empirical-v1|seasonal-quarterly-change-empirical-v1|shrunk-quarterly-ratio-empirical-v1 --as-of YYYY-MM-DDTHH:MM:SSZ [--decimal-places 6] [--expect-receipt <digest>]";
pub const ROBOT_DOCS_JSON: &str = concat!(
    r#"{"schema":"fmine.forecast-record-candidate.v1","additive_schema":"fmine.forecast-record-candidate.v2","model":"pooled-quarterly-ratio-empirical-v1","models":["pooled-quarterly-ratio-empirical-v1","seasonal-quarterly-ratio-empirical-v1","pooled-quarterly-change-empirical-v1","seasonal-quarterly-change-empirical-v1","shrunk-quarterly-ratio-empirical-v1"],"#,
    r#""shrunk":"Exact rational site-to-pool quantile shrinkage (w = n_site / (n_site + 4)) blending each site's own empirical ratio quantiles with the cross-site pooled quantiles; sites with zero own transitions receive w = 0 (pooled). Uncalibrated; distinct from persistence whenever site ratios differ from the cross-site pool.","#,
    r#""expect_receipt":"Optionally supply --expect-receipt with the 64 lowercase hex digits from a previous unsigned build. Replays the model and original sources and refuses FMINE-REF-505 on mismatch. Issuance and timestamping are separate.","#,
    r#""seasonal":"Explicit seasonal models select equal-horizon windows whose destination calendar quarter matches the scored quarter, across all frozen live sites and years. All original sources remain required; other-season transitions retain both endpoints in off_season_pairs. Missing or inadmissible in-season windows remain in excluded_pairs. Empty seasonal pools refuse without fallback. Model identity is receipt-bound; the registered all-season ratio persistence comparator is unchanged. This is an uncalibrated modeling assumption, not evidence of seasonality or forecasting skill.","#,
    r#""additive":"Explicit change models pool exact after-before differences separately for each target. Signed or zero cost/capex histories remain admissible; production histories must be nonnegative. Point and interval are latest + Q(1/2) and latest + [Q(alpha/2),Q(1-alpha/2)] in the target's unit. Negative production bounds refuse before decimal rounding; nothing is clamped. Zero cost/capital points can therefore retain nonzero predictive width. Pooling absolute changes across sites assumes transferable changes, not relative growth or estimated site effects. Additive reports use v2 schemas, changes/change_count/lower_change/median_change/upper_change and an explicit change_unit; ratio v1 output, frozen rules, CSV and comparator semantics remain unchanged.","#,
    r#""status":"draft; uncalibrated; not issued or externally timestamped","targets":{"fy_minus_9m":["au_prod_100_koz","cu_prod_100_kt"],"q4_qtd":["aisc_usd_per_oz","tcc_usd_per_oz","c1_usd_per_lb","aisc_usd_per_lb"],"quarter_qtd":["au_prod_100_koz","cu_prod_100_kt","aisc_usd_per_oz","tcc_usd_per_oz","c1_usd_per_lb","aisc_usd_per_lb","capex_usd_m","capex_sustaining_usd_m","capex_projects_usd_m"],"quarter_qtd_nowcast":["au_prod_100_koz","cu_prod_100_kt","aisc_usd_per_oz","tcc_usd_per_oz","c1_usd_per_lb","aisc_usd_per_lb","capex_usd_m","capex_sustaining_usd_m","capex_projects_usd_m"]},"#,
    r#""quarterly":"Quarterly targets use the quarter after one common persistence point unless rules declare target_quarter with quarter_qtd. That opt-in freezes a later original QTD target, a proof deadline strictly before quarter start, and equal-horizon historical windows. It sets nowcast_from_utc to target start. Original quarterly outcomes and matching quarterly guidance only. Legacy quarter_qtd cut/proof must precede quarter end.","#,
    r#""post_quarter_nowcast":"Every target explicitly declares quarter_qtd_nowcast; nowcast_from_utc equals quarter end and proof_by_utc is later but strictly before mandatory earliest_outcome_release_utc. outcome_release_basis must cover preliminary announcements, not just later workbooks. Cut/proof follow quarter end; candidate cuts and authenticated scoring proofs must precede every FACT-cited original workbook/HTML publication day. Scoring requires an original Mine Stats release and label=nowcast. Distinct candidate/assessment schemas prevent mixing with advance forecasts; legacy rules are unchanged.","#,
    r#""inputs":"Explicit rules and evidence cut; only required original Mine Stats releases with verified hashes and semantic source Claims","live_points":"Ratio models require positive production points. Additive models also admit an unflagged numeric zero production point, retaining nonnegative predicted bounds without clamping. Supported cost and capex targets retain signed or zero printed values with verified ownership and no overlapping site status. Ratio history requires positive observations; additive admission checks ownership and numeric status on every signed or zero history and point observation.","#,
    r#""estimate":"Ratio models multiply the point-quarter observation by their historical quarterly-ratio median; change models add the median difference.","interval":"Ratio models multiply the latest observation by inverse empirical CDF tails, ordering products for signed amounts. Only the all-season ratio model's exact bounds equal the registered persistence baseline. Additive models use ordered translated tails.","#,
    r#""rounding":"CSV lower bounds round toward negative infinity, upper bounds toward positive infinity, points to nearest with ties toward positive infinity; 0 through 12 decimal places, default 6; no negative zero","outputs":"Complete live-site/target forecasts_csv, exact and serialized rows, excluded transitions, source Claims, input manifest and deterministic receipt","manifest_inputs_toml":"Copy-ready [[input]] rows for the consumed workbooks, using their registered publication day and retrieval upper bound. Null if any required workbook lacks a publication day.","missing":"Missing required sources or live point observations refuse; missing historical quarters never bridge, and no comparative substitution or silent population shrinkage occurs","issuance":"Does not change files, supply an author attestation, freeze a forecast or obtain a timestamp; review and use the existing record workflow","#,
    r#""capex":"Total, minesite-sustaining and project capital expenditures are distinct printed Minestats site rows in USD millions, admitted only for quarter_qtd or quarter_qtd_nowcast. No scope substitution, cumulative subtraction, alias-based redefinition or ownership conversion is permitted. Candidates and persistence require stable ownership across eligible history and the point. Outcomes and quarterly guidance must match that usable point's ownership; incompatible outcomes remain unresolved. Guidance must name the matching issuer-reported capital scope. Status-derived Nil never becomes zero."}"#,
);

const VERB: &str = "forecast record build";
const MAX_RULES_BYTES: u64 = 1024 * 1024;
const NO_CLAIM: &str = "Uncalibrated draft under an explicitly selected empirical model. Historical pooled ratios do not establish independent, stationary or calibrated future outcomes. Exact interval bounds equal the registered persistence baseline; decimal export may widen them. This does not issue or time-prove a forecast, supply an author attestation, or establish forecasting skill. From registered public evidence; no affiliation implied.";
const SYNTHETIC_NO_CLAIM: &str = "Synthetic, uncalibrated draft from invented source workbooks. It demonstrates the empirical calculation and does not describe an actual issuer or establish forecasting skill. Exact interval bounds equal the persistence baseline on the same synthetic inputs; decimal export may widen them. This does not issue or time-prove a forecast or supply an author attestation.";
const SEASONAL_NO_CLAIM: &str = "Uncalibrated seasonal draft under an explicitly selected empirical model. Same-calendar-quarter historical transitions do not establish seasonality, stable future outcomes, calibrated coverage or forecasting skill. The registered all-season persistence comparator is unchanged; decimal export may widen candidate bounds. This does not issue or time-prove a forecast or supply an author attestation. From registered public evidence; no affiliation implied.";
const SYNTHETIC_SEASONAL_NO_CLAIM: &str = "Synthetic, uncalibrated seasonal draft from invented source workbooks. It demonstrates same-calendar-quarter empirical ratios and does not describe an actual issuer, establish seasonality or forecasting skill. The registered all-season persistence comparator is unchanged; decimal export may widen candidate bounds. This does not issue or time-prove a forecast or supply an author attestation.";
const CHANGE_NO_CLAIM: &str = "Uncalibrated additive-change draft under an explicitly selected empirical model. Pooling absolute adjacent-quarter changes across sites assumes transferable changes in the target's unit; it does not establish exchangeability, seasonality, stable future outcomes, calibrated coverage or forecasting skill. The registered all-season ratio persistence comparator is unchanged; decimal export may widen candidate bounds. This does not issue or time-prove a forecast or supply an author attestation. From registered public evidence; no affiliation implied.";
const SYNTHETIC_CHANGE_NO_CLAIM: &str = "Synthetic, uncalibrated additive-change draft from invented source workbooks. It demonstrates absolute adjacent-quarter changes in the target's unit, not an actual issuer forecast. Pooling across sites and any seasonal selection are declared assumptions, with no calibrated coverage or forecasting-skill claim. The registered all-season ratio persistence comparator is unchanged; decimal export may widen candidate bounds. This does not issue or time-prove a forecast or supply an author attestation.";

const SHRUNK_NO_CLAIM: &str = "Uncalibrated site-shrunk empirical ratio draft (exact rational weight w = n_site / (n_site + 4) toward the cross-site pool). Does not establish calibrated coverage, stationarity, or superior forecasting skill over persistence. The registered all-season persistence comparator is unchanged. From registered public evidence; no affiliation implied.";
const SYNTHETIC_SHRUNK_NO_CLAIM: &str = "Synthetic, uncalibrated site-shrunk empirical ratio draft from invented source workbooks (w = n_site / (n_site + 4)). Demonstrates exact rational quantile shrinkage and does not describe an actual issuer or establish forecasting skill.";

fn no_claim(report: &PublicCandidate) -> &'static str {
    if report.rules.target_quarter.is_some() {
        return "Uncalibrated pre-quarter draft. Equal-horizon historical changes are model inputs. Output retains the declared evidence lane and requires separate author review and a timestamped record.";
    }
    if matches!(
        report.candidate.model_id,
        CHANGE_MODEL_ID | SEASONAL_CHANGE_MODEL_ID
    ) {
        if report.synthetic {
            SYNTHETIC_CHANGE_NO_CLAIM
        } else {
            CHANGE_NO_CLAIM
        }
    } else if report.candidate.model_id == SHRUNK_MODEL_ID {
        if report.synthetic {
            SYNTHETIC_SHRUNK_NO_CLAIM
        } else {
            SHRUNK_NO_CLAIM
        }
    } else if report.candidate.model_id == SEASONAL_MODEL_ID {
        if report.synthetic {
            SYNTHETIC_SEASONAL_NO_CLAIM
        } else {
            SEASONAL_NO_CLAIM
        }
    } else if report.synthetic {
        SYNTHETIC_NO_CLAIM
    } else {
        NO_CLAIM
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub rules: PathBuf,
    pub model: CandidateModel,
    pub as_of: String,
    pub decimal_places: u32,
    pub expected_receipt: Option<Digest32>,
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
            "--rules" | "--as-of" | "--model" | "--decimal-places" | "--expect-receipt"
            | "--workspace" | "--format" => {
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
    if words != ["forecast", "record", "build"] {
        return Err(format!("expected {USAGE}"));
    }
    let required = |key| {
        values
            .get(key)
            .copied()
            .ok_or_else(|| format!("{VERB} requires {key}"))
    };
    let model = parse_model("--model", required("--model")?)?;
    let as_of = required("--as-of")?;
    if parse_utc(as_of).is_none() {
        return Err("--as-of requires YYYY-MM-DDTHH:MM:SSZ".into());
    }
    let decimal_places = parse_decimal_places(values.get("--decimal-places").copied())?;
    let expected_receipt = parse_expected_receipt(values.get("--expect-receipt").copied())?;
    let format = match values.get("--format").copied() {
        None | Some("json") => OutputFormat::Json,
        Some("markdown" | "md") if !json => OutputFormat::Markdown,
        Some("markdown" | "md") => return Err("--json conflicts with Markdown format".into()),
        _ => return Err("--format requires json|markdown".into()),
    };
    Ok((
        Command {
            rules: PathBuf::from(required("--rules")?),
            model,
            as_of: as_of.into(),
            decimal_places,
            expected_receipt,
        },
        format,
        values
            .get("--workspace")
            .map_or_else(|| default_root.to_path_buf(), |p| PathBuf::from(*p)),
    ))
}

pub(super) fn parse_model(flag: &str, value: &str) -> Result<CandidateModel, String> {
    match value {
        MODEL_ID => Ok(CandidateModel::PooledQuarterlyRatio),
        SEASONAL_MODEL_ID => Ok(CandidateModel::SeasonalQuarterlyRatio),
        CHANGE_MODEL_ID => Ok(CandidateModel::PooledQuarterlyChange),
        SEASONAL_CHANGE_MODEL_ID => Ok(CandidateModel::SeasonalQuarterlyChange),
        SHRUNK_MODEL_ID => Ok(CandidateModel::ShrunkQuarterlyRatio),
        _ => Err(format!(
            "{flag} requires {MODEL_ID}|{SEASONAL_MODEL_ID}|{CHANGE_MODEL_ID}|{SEASONAL_CHANGE_MODEL_ID}|{SHRUNK_MODEL_ID}"
        )),
    }
}

pub(super) fn parse_decimal_places(value: Option<&str>) -> Result<u32, String> {
    value
        .unwrap_or("6")
        .parse::<u32>()
        .ok()
        .filter(|n| *n <= 12)
        .ok_or_else(|| "--decimal-places requires an integer from 0 through 12".into())
}

pub(super) fn parse_expected_receipt(value: Option<&str>) -> Result<Option<Digest32>, String> {
    value
        .map(|text| {
            parse_hex32(text)
                .map(Digest32)
                .ok_or_else(|| "--expect-receipt requires 64 lowercase hexadecimal digits".into())
        })
        .transpose()
}

pub(super) fn require_candidate_receipt(
    expected: Option<Digest32>,
    reproduced: Digest32,
) -> Result<(), Refusal> {
    if let Some(expected) = expected
        && expected != reproduced
    {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            format!("forecast candidate receipt: expected {expected}, reproduced {reproduced}"),
        ));
    }
    Ok(())
}

#[must_use]
pub fn execute(command: &Command, root: &Path) -> Envelope {
    let actions = vec![
        NextAction::new(
            "fmine forecast record check --record <directory>",
            "Check the reviewed manifest and exported forecast CSV before requesting timestamps",
        ),
        NextAction::new(
            "fmine robot-docs",
            "Review draft generation, source requirements and the separate frozen-record workflow",
        ),
    ];
    let result = read_rules(&root.join(&command.rules)).and_then(|bytes| {
        let report = fmine_public::forecast::build_with_model(
            root,
            &bytes,
            &command.as_of,
            command.decimal_places,
            command.model,
        )?;
        require_candidate_receipt(command.expected_receipt, report.digest)?;
        Ok(report)
    });
    match result {
        Ok(report) => {
            let inputs = manifest_inputs_toml(&report.sources);
            let mut envelope = Envelope::ok(VERB, render_json(&report, inputs.as_deref()), actions);
            envelope.no_claim = Some(no_claim(&report));
            envelope.rendered_markdown = Some(render_markdown(&report, inputs.as_deref()));
            envelope
        }
        Err(refusal) => Envelope::refused(VERB, refusal, actions),
    }
}

fn read_rules(path: &Path) -> Result<Vec<u8>, Refusal> {
    let unreadable = |e: std::io::Error| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("forecast candidate rules {}: {e}", path.display()),
        )
    };
    let metadata = std::fs::metadata(path).map_err(unreadable)?;
    if !metadata.is_file() || metadata.len() > MAX_RULES_BYTES {
        return Err(super::invalid(
            "candidate rules must be a regular file no larger than 1 MiB",
        ));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(unreadable)?
        .take(MAX_RULES_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(unreadable)?;
    if bytes.len() as u64 > MAX_RULES_BYTES {
        return Err(super::invalid(
            "candidate rules grew beyond their byte limit",
        ));
    }
    Ok(bytes)
}

fn exact(value: Rat) -> String {
    if value.den() == 1 {
        value.num().to_string()
    } else {
        format!("{}/{}", value.num(), value.den())
    }
}

fn optional(value: Option<&str>) -> String {
    value.map_or_else(|| "null".into(), js)
}

fn row_json(row: &ForecastRow) -> String {
    format!(
        "{{\"site\":{},\"target\":{},\"point\":{},\"lower\":{},\"upper\":{},\"uncalibrated\":true}}",
        js(&row.site),
        js(&row.target),
        js(&exact(row.point)),
        js(&exact(row.lo)),
        js(&exact(row.hi)),
    )
}

fn target_json(target: &Target) -> String {
    use fmine_calib::record::TargetMetric;
    let metric = TargetMetric::from_target(target);
    let unit = metric.map(TargetMetric::unit);
    let basis = match metric {
        Some(TargetMetric::GoldProduction | TargetMetric::CopperProduction) => Some("100%"),
        Some(TargetMetric::GoldAisc | TargetMetric::GoldTcc) => {
            Some("reported_rate_per_ounce_sold")
        }
        Some(TargetMetric::CopperC1 | TargetMetric::CopperAisc) => {
            Some("reported_rate_per_copper_pound_sold")
        }
        Some(TargetMetric::CapexTotal) => Some("issuer_reported_total_capital_expenditures"),
        Some(TargetMetric::CapexSustaining) => {
            Some("issuer_reported_minesite_sustaining_capital_expenditures")
        }
        Some(TargetMetric::CapexProjects) => Some("issuer_reported_project_capital_expenditures"),
        None => None,
    };
    let outcome = match target.outcome {
        Outcome::FyMinus9m => "fy_minus_9m",
        Outcome::Q4Qtd => "q4_qtd",
        Outcome::QuarterQtd => "quarter_qtd",
        Outcome::QuarterQtdNowcast => "quarter_qtd_nowcast",
    };
    format!(
        "{{\"id\":{},\"field\":{},\"quantity\":{},\"scored_quantity\":{},\"unit\":{},\"basis\":{},\"outcome\":{}}}",
        js(&target.id),
        js(&target.field),
        js(&target.quantity),
        js(&target.scored_quantity),
        optional(unit),
        optional(basis),
        js(outcome),
    )
}

fn source_json(source: &CandidateSource) -> String {
    format!(
        "{{\"file\":{},\"release\":{},\"url\":{},\"sha256\":{},\"bytes\":{},\"retrieved_utc\":{},\"available_by_utc\":{},\"published_at\":{},\"published_at_basis\":{}}}",
        js(&source.file),
        js(&source.release),
        js(&source.url),
        js(&source.sha256),
        source.bytes,
        js(&source.retrieved_utc),
        js(&source.available_by_utc),
        optional(source.published_at.as_deref()),
        optional(source.published_at_basis.as_deref()),
    )
}

/// The forecast manifest requires a single retrieval timestamp. The conservative availability time
/// can be later than retrieval when publication is only known to the day.
fn manifest_inputs_toml(sources: &[CandidateSource]) -> Option<String> {
    let mut rows = String::new();
    for source in sources {
        let publication_day = source.published_at.as_deref()?;
        let retrieved = format_utc(retrieval_upper(&source.retrieved_utc).ok()?);
        // The registry TOML subset rejects control characters. JSON's quote and backslash escaping
        // fits the same subset for the remaining string literals.
        let _ = writeln!(
            rows,
            "\n[[input]]\ndoc_id = {}\nurl = {}\npublication_date = {}\nretrieved_utc = {}\nbytes = {}\nsha256 = {}",
            js(&source.file),
            js(&source.url),
            js(publication_day),
            js(&retrieved),
            source.bytes,
            js(&source.sha256),
        );
    }
    Some(rows)
}

fn observation_json(observation: &CandidateObservation) -> String {
    format!(
        "{{\"site\":{},\"target\":{},\"quarter\":{},\"role\":{},\"source\":{},\"sha256\":{},\"value\":{},\"reason\":{},\"claim\":{}}}",
        js(&observation.site),
        js(&observation.target),
        js(&observation.quarter.to_string()),
        js(observation.role),
        js(&observation.source),
        js(&observation.sha256),
        observation
            .value
            .map_or_else(|| "null".into(), |value| js(&exact(value))),
        optional(observation.reason.as_deref()),
        observation
            .claim
            .as_ref()
            .map_or_else(|| "null".into(), |claim| claim.to_json()),
    )
}

fn excluded_json(pair: &ExcludedPair) -> String {
    let number = |value: Option<Rat>| value.map_or_else(|| "null".into(), |v| js(&exact(v)));
    format!(
        "{{\"site\":{},\"from\":{},\"to\":{},\"before\":{},\"after\":{}}}",
        js(&pair.site),
        js(&pair.from.to_string()),
        js(&pair.to.to_string()),
        number(pair.before),
        number(pair.after),
    )
}

fn pool_json(pool: &CandidatePool, unit: Option<&str>) -> String {
    let season = pool
        .seasonal_destination_quarter
        .map_or_else(String::new, |q| {
            format!(
                ",\"seasonal_destination_quarter\":{q},\"off_season_pairs\":[{}]",
                pool.off_season_pairs
                    .iter()
                    .map(excluded_json)
                    .collect::<Vec<_>>()
                    .join(","),
            )
        });
    let (noun, plural, meaning) = match pool.kind {
        ChangeKind::Ratio => ("ratio", "ratios", String::new()),
        ChangeKind::Additive => (
            "change",
            "changes",
            format!(
                ",\"change_kind\":\"additive\",\"change_unit\":{}",
                optional(unit)
            ),
        ),
    };
    format!(
        "{{\"target\":{},\"from\":{},\"through\":{},\"point_quarter\":{}{meaning},\"{noun}_count\":{},\"{plural}\":[{}],\"excluded_pairs\":[{}],\"lower_{noun}\":{},\"median_{noun}\":{},\"upper_{noun}\":{}{season}}}",
        js(&pool.target),
        js(&pool.pool_from.to_string()),
        js(&pool.pool_through.to_string()),
        js(&pool.point_quarter.to_string()),
        pool.changes.len(),
        pool.changes
            .iter()
            .map(|value| js(&exact(*value)))
            .collect::<Vec<_>>()
            .join(","),
        pool.excluded_pairs
            .iter()
            .map(excluded_json)
            .collect::<Vec<_>>()
            .join(","),
        js(&exact(pool.lower_change)),
        js(&exact(pool.median_change)),
        js(&exact(pool.upper_change)),
    )
}

fn render_json(report: &PublicCandidate, inputs: Option<&str>) -> String {
    let candidate = &report.candidate;
    let horizon = if report
        .rules
        .targets
        .iter()
        .any(|t| t.outcome.is_quarterly())
    {
        format!(
            ",\"outcome_quarter\":{}",
            report
                .rules
                .outcome_quarter()
                .map_or_else(|_| "null".into(), |quarter| js(&quarter.to_string())),
        )
    } else {
        String::new()
    };
    let post_quarter = report.rules.is_post_quarter_nowcast();
    let additive = candidate
        .pools
        .iter()
        .any(|pool| pool.kind == ChangeKind::Additive);
    let schema = match (post_quarter, additive) {
        (true, true) => "fmine.forecast-record-nowcast-candidate.v2",
        (false, true) => "fmine.forecast-record-candidate.v2",
        (true, false) => "fmine.forecast-record-nowcast-candidate.v1",
        (false, false) => "fmine.forecast-record-candidate.v1",
    };
    let horizon = if post_quarter {
        let publications = report.nowcast_publications.iter().map(|source| {
            format!(
                "{{\"file\":{},\"sha256\":{},\"published_at\":{},\"published_at_basis\":{},\"publication_day_start_utc\":{}}}",
                js(&source.file), js(&source.sha256), js(&source.published_at),
                js(&source.published_at_basis), js(&fmine_calib::record::format_utc(source.day_start_utc)),
            )
        }).collect::<Vec<_>>().join(",");
        let availability = report.rules.nowcast_availability.as_ref().map_or_else(
            || "null".into(),
            |declared| format!(
                "{{\"earliest_release_utc\":{},\"basis\":{},\"proof_deadline_utc\":{},\"independently_verified\":false}}",
                js(&fmine_calib::record::format_utc(declared.earliest_release_utc)),
                js(&declared.basis), js(&fmine_calib::record::format_utc(report.rules.dates.proof_by)),
            ),
        );
        format!(
            "{horizon},\"label\":\"nowcast\",\"timing_mode\":\"post_quarter_prepublication\",\"declared_outcome_release\":{availability},\"publication_boundaries\":[{publications}]"
        )
    } else if let (Some(_), Ok(lag)) = (report.rules.target_quarter, report.rules.persistence_lag())
    {
        format!(
            "{horizon},\"label\":\"forecast\",\"timing_mode\":\"pre_quarter\",\"history_lag_quarters\":{lag},\"proof_deadline_utc\":{}",
            js(&fmine_calib::record::format_utc(
                report.rules.dates.proof_by
            )),
        )
    } else {
        horizon
    };
    format!(
        "{{\"schema\":\"{schema}\",\"status\":\"draft\",\"model\":{},\"issuer\":{},\"record_id\":{},\"as_of\":{}{horizon},\"synthetic\":{},\"uncalibrated\":true,\"issued\":false,\"attestation\":null,\"timestamp_proof\":null,\"alpha\":{},\"decimal_places\":{},\"rounding\":\"lower_down_upper_up_point_nearest_ties_up\",\"rules_digest\":{},\"rules_file_sha256\":{},\"registry_sha256\":{},\"receipt_digest\":{},\"forecasts_csv\":{},\"targets\":[{}],\"exact_forecasts\":[{}],\"serialized_forecasts\":[{}],\"not_published_sites\":[{}],\"pools\":[{}],\"input_manifest\":[{}],\"manifest_inputs_toml\":{},\"observations\":[{}]}}",
        js(candidate.model_id),
        js(&report.rules.issuer),
        js(&report.rules.record_id),
        js(&report.as_of),
        report.synthetic,
        js(&exact(candidate.alpha)),
        candidate.decimal_places,
        js(&report.rules_digest.to_hex()),
        js(&report.rules_file_sha256.to_hex()),
        js(&report.registry_sha256.to_hex()),
        js(&report.digest.to_hex()),
        js(&candidate.csv),
        report
            .rules
            .targets
            .iter()
            .map(target_json)
            .collect::<Vec<_>>()
            .join(","),
        candidate
            .exact_rows
            .iter()
            .map(row_json)
            .collect::<Vec<_>>()
            .join(","),
        candidate
            .serialized_rows
            .iter()
            .map(row_json)
            .collect::<Vec<_>>()
            .join(","),
        candidate
            .not_published_sites
            .iter()
            .map(|site| js(site))
            .collect::<Vec<_>>()
            .join(","),
        candidate
            .pools
            .iter()
            .map(|pool| {
                let unit = report
                    .rules
                    .targets
                    .iter()
                    .find(|target| target.id == pool.target)
                    .and_then(fmine_calib::record::TargetMetric::from_target)
                    .map(fmine_calib::record::TargetMetric::unit);
                pool_json(pool, unit)
            })
            .collect::<Vec<_>>()
            .join(","),
        report
            .sources
            .iter()
            .map(source_json)
            .collect::<Vec<_>>()
            .join(","),
        optional(inputs),
        report
            .observations
            .iter()
            .map(observation_json)
            .collect::<Vec<_>>()
            .join(","),
    )
}

fn render_markdown(report: &PublicCandidate, inputs: Option<&str>) -> String {
    let mut out = format!(
        "# {}\n\nModel: `{}`. Evidence cut: `{}`. Calibration: **uncalibrated**.\n\nEvidence lane: **{}**.\n\n{}\n\n## Targets\n\n",
        if report.rules.is_post_quarter_nowcast() {
            "Draft post-quarter nowcast candidate"
        } else {
            "Draft forecast candidate"
        },
        report.candidate.model_id,
        report.as_of,
        if report.synthetic {
            "synthetic"
        } else {
            "registered public sources"
        },
        no_claim(report),
    );
    if report
        .rules
        .targets
        .iter()
        .any(|t| t.outcome.is_quarterly())
        && let Ok(quarter) = report.rules.outcome_quarter()
    {
        let _ = writeln!(
            out,
            "Scored quarter: **{}**, from that quarter's original QTD release. Annual guidance is ineligible. {}\n",
            quarter,
            if report.rules.is_post_quarter_nowcast() {
                "Post-quarter nowcast: scored separately from advance forecasts. The complete proof must meet the frozen deadline and precede every registered original publication day."
            } else if report.rules.target_quarter.is_some() {
                "The information cut and complete proof interval must meet the frozen deadline before quarter start."
            } else {
                "The information cut and complete record time proof must precede quarter end."
            }
        );
    }
    if let Some(declared) = &report.rules.nowcast_availability {
        let _ = writeln!(
            out,
            "Declared earliest outcome release, including preliminary announcements: **{}**. Basis: {}. Proof deadline: **{}**. This declaration and the registry do not independently establish that no earlier publication exists.\n",
            fmine_calib::record::format_utc(declared.earliest_release_utc),
            crate::guidance::text(&declared.basis),
            fmine_calib::record::format_utc(report.rules.dates.proof_by),
        );
    }
    for target in &report.rules.targets {
        let _ = writeln!(
            out,
            "- **{}**: {}; {}.",
            target.id, target.quantity, target.scored_quantity
        );
    }
    out.push_str("\n## Exact model values\n\n| Site | Target | Model point | Lower | Upper |\n|---|---|---:|---:|---:|\n");
    for row in &report.candidate.exact_rows {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} |",
            row.site.replace('|', "\\|"),
            row.target.replace('|', "\\|"),
            exact(row.point),
            exact(row.lo),
            exact(row.hi)
        );
    }
    out.push_str("\n## Historical pools\n\n");
    let excluded = if report.rules.target_quarter.is_some() {
        "excluded equal-horizon windows"
    } else {
        "excluded adjacent pairs"
    };
    for pool in &report.candidate.pools {
        let _ = writeln!(
            out,
            "- {}: {} {}, {} {excluded}, {} through {}; latest observation {}.",
            pool.target,
            pool.changes.len(),
            match pool.kind {
                ChangeKind::Ratio => "ratios",
                ChangeKind::Additive => "additive changes in the target's unit",
            },
            pool.excluded_pairs.len(),
            pool.pool_from,
            pool.pool_through,
            pool.point_quarter
        );
        if report.candidate.model_id == SHRUNK_MODEL_ID {
            out.push_str(
                "  Displayed quantiles in JSON reflect the cross-site pool; each site row blends its own empirical ratio quantiles with this pool using exact rational weight w = n_site / (n_site + 4) (w = 0 when n_site = 0).\n",
            );
        }
        if let Some(q) = pool.seasonal_destination_quarter {
            let _ = writeln!(
                out,
                "  Selected transitions end in calendar Q{q}; {} other-season pairs remain in the JSON audit. {}",
                pool.off_season_pairs.len(),
                match pool.kind {
                    ChangeKind::Ratio =>
                        "Missing or nonpositive selected pairs are excluded without bridging gaps.",
                    ChangeKind::Additive =>
                        "Missing or negative-production selected pairs are excluded without bridging gaps; signed costs and capital expenditures remain admissible.",
                },
            );
        }
    }
    let _ = write!(
        out,
        "\n## Complete candidate CSV\n\nBounds round outward to {} decimal places; points round to nearest with ties toward positive infinity. Zero is never printed with a minus sign.\n\n```csv\n{}```\n\n## Source manifest\n\n",
        report.candidate.decimal_places, report.candidate.csv,
    );
    for source in &report.sources {
        let _ = writeln!(
            out,
            "- `{}` ({}): SHA-256 `{}`; available by `{}`.",
            source.file, source.release, source.sha256, source.available_by_utc
        );
    }
    if let Some(rows) = inputs {
        let _ = write!(
            out,
            "\n### Record manifest input rows\n\n```toml\n{rows}```\n"
        );
    }
    if !report.candidate.not_published_sites.is_empty() {
        let _ = writeln!(
            out,
            "\nNot published under the rules: {}.",
            report.candidate.not_published_sites.join(", ")
        );
    }
    let _ = writeln!(
        out,
        "\nCandidate receipt: `{}`. The JSON view retains every source observation and Claim.",
        report.digest.to_hex()
    );
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use fmine_io::omf::json::parse;

    #[test]
    fn capital_target_rendering_retains_printed_scope_and_quarterly_admission() {
        for (field, basis) in [
            ("capex_usd_m", "issuer_reported_total_capital_expenditures"),
            (
                "capex_sustaining_usd_m",
                "issuer_reported_minesite_sustaining_capital_expenditures",
            ),
            (
                "capex_projects_usd_m",
                "issuer_reported_project_capital_expenditures",
            ),
        ] {
            for outcome in [Outcome::QuarterQtd, Outcome::QuarterQtdNowcast] {
                let mut target = Target {
                    // A caller's alias must not turn a printed capital amount into production.
                    id: "production".into(),
                    quantity: "declared capital budget".into(),
                    scored_quantity: "printed quarterly expenditure".into(),
                    field: field.into(),
                    outcome,
                };
                let rendered = parse(target_json(&target).as_bytes()).unwrap();
                assert_eq!(rendered.get("id").unwrap().as_str(), Some("production"));
                assert_eq!(rendered.get("field").unwrap().as_str(), Some(field));
                assert_eq!(rendered.get("unit").unwrap().as_str(), Some("usd_m"));
                assert_eq!(rendered.get("basis").unwrap().as_str(), Some(basis));

                // A legacy annual or rate outcome cannot acquire capex semantics in rendering.
                for legacy in [Outcome::FyMinus9m, Outcome::Q4Qtd] {
                    target.outcome = legacy;
                    let inadmissible = target_json(&target);
                    assert!(inadmissible.contains("\"unit\":null,\"basis\":null"));
                }
            }
        }
    }
}
