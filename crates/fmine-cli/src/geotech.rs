//! Highwall geotechnical TARP and limit-equilibrium (LEM) CLI slice (`BD-9VSU` / `NB-12`).
//! Determinism: BitwisePortable
//!
//! No-claim boundary (`INV-002`): evaluates submitted TARP stream readings and Bishop/Janbu/Fellenius
//! slice inputs with analytical implicit-differentiation pore-pressure Jacobians (`∂FoS/∂u_k`).
//! Supplies zero geotechnical signoff, execution authorization, or regulatory compliance claim.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_geotech::lem::{
    LemMethod, LemSectionInput, PorePressureProvenance, SliceSpec, solve_lem_section,
};
use fmine_geotech::tarp::{
    AntecedentRainfallObservation, CreepDecelerationClaim, StreamReadingState, TarpEvaluationInput,
    TarpLevel, TarpState, TarpStreamObservation, evaluate_tarp,
};
use fmine_registry::toml_subset::{TomlDoc, TomlRow, TomlValue, parse_subset};
use fmine_units::Qty;

use crate::{Envelope, NextAction, ROBOT_DOCS_WHY, json_string as js, worksheet_input};

pub(super) const VERB: &str = "geotech tarp";
pub(super) const USAGE: &str = "geotech tarp (--synthetic | --input <worksheet.toml>)";
pub(super) const SCHEMA: &str = "fmine.geotech-tarp.v1";
pub(super) const MAX_WORKSHEET_BYTES: u64 = 131_072;

const NO_CLAIM: &str = "Evaluates declared synthetic or worksheet TARP and limit-equilibrium inputs only. Supplies no geotechnical signoff, execution authorization, reserve classification, or regulatory compliance claim (INV-002).";

/// Input mode shared across read-only domain CLI slices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SliceInput {
    Synthetic,
    Worksheet(PathBuf),
}

pub(super) fn parse_slice_args(
    words: &[String],
    first: &str,
    second: &str,
    usage: &str,
) -> Result<SliceInput, String> {
    let err = || format!("expected 'fmine {usage}'");
    if words.first().map(String::as_str) != Some(first)
        || words.get(1).map(String::as_str) != Some(second)
    {
        return Err(err());
    }
    match &words[2..] {
        [flag] if flag == "--synthetic" => Ok(SliceInput::Synthetic),
        [flag, path] if flag == "--input" && !path.trim().is_empty() && !path.starts_with("--") => {
            Ok(SliceInput::Worksheet(PathBuf::from(path)))
        }
        _ => Err(err()),
    }
}

pub(super) fn default_next_actions() -> Vec<NextAction> {
    vec![NextAction::new("fmine robot-docs", ROBOT_DOCS_WHY)]
}

pub(super) fn invalid_input(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::BasisMismatch105, detail.into())
}

pub(super) fn load_worksheet(
    root: &Path,
    path: &Path,
    label: &str,
    expected_schema: &str,
) -> Result<(TomlDoc, String), Refusal> {
    let full = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    let (text, source) = worksheet_input::read(&full, label, MAX_WORKSHEET_BYTES)?;
    let doc =
        parse_subset(&text).map_err(|e| invalid_input(format!("{label} parse error: {e}")))?;
    let schema = top_req_str(&doc, "schema")?;
    if schema != expected_schema {
        return Err(invalid_input(format!(
            "{label} schema must be '{expected_schema}', got '{schema}'"
        )));
    }
    Ok((doc, worksheet_input::source_json(&source, text.len())))
}

pub(super) fn top_req_str<'a>(doc: &'a TomlDoc, key: &str) -> Result<&'a str, Refusal> {
    match doc.top_get(key).map(|f| &f.value) {
        Some(TomlValue::Str(s)) if !s.trim().is_empty() => Ok(s.as_str()),
        Some(_) => Err(invalid_input(format!(
            "top-level '{key}' must be a non-empty string"
        ))),
        None => Err(invalid_input(format!(
            "missing required top-level key '{key}'"
        ))),
    }
}

pub(super) fn top_opt_str<'a>(doc: &'a TomlDoc, key: &str) -> Result<Option<&'a str>, Refusal> {
    match doc.top_get(key).map(|f| &f.value) {
        Some(TomlValue::Str(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(invalid_input(format!("top-level '{key}' must be a string"))),
        None => Ok(None),
    }
}

pub(super) fn top_req_f64(doc: &TomlDoc, key: &str) -> Result<f64, Refusal> {
    let field = doc
        .top_get(key)
        .ok_or_else(|| invalid_input(format!("missing required top-level key '{key}'")))?;
    val_to_f64(&field.value, key)
}

pub(super) fn top_opt_f64(doc: &TomlDoc, key: &str) -> Result<Option<f64>, Refusal> {
    match doc.top_get(key) {
        Some(f) => val_to_f64(&f.value, key).map(Some),
        None => Ok(None),
    }
}

pub(super) fn top_req_u64(doc: &TomlDoc, key: &str) -> Result<u64, Refusal> {
    let field = doc
        .top_get(key)
        .ok_or_else(|| invalid_input(format!("missing required top-level key '{key}'")))?;
    val_to_u64(&field.value, key)
}

pub(super) fn top_req_bool(doc: &TomlDoc, key: &str) -> Result<bool, Refusal> {
    let s = top_req_str(doc, key)?;
    str_to_bool(s, key)
}

pub(super) fn row_req_str<'a>(row: &'a TomlRow, key: &str) -> Result<&'a str, Refusal> {
    match row.get(key).map(|f| &f.value) {
        Some(TomlValue::Str(s)) if !s.trim().is_empty() => Ok(s.as_str()),
        Some(_) => Err(invalid_input(format!(
            "line {}: [[{}]].{key} must be a non-empty string",
            row.line, row.table
        ))),
        None => Err(invalid_input(format!(
            "line {}: [[{}]] missing required key '{key}'",
            row.line, row.table
        ))),
    }
}

pub(super) fn row_opt_str<'a>(row: &'a TomlRow, key: &str) -> Result<Option<&'a str>, Refusal> {
    match row.get(key).map(|f| &f.value) {
        Some(TomlValue::Str(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(invalid_input(format!(
            "line {}: [[{}]].{key} must be a string",
            row.line, row.table
        ))),
        None => Ok(None),
    }
}

pub(super) fn row_req_f64(row: &TomlRow, key: &str) -> Result<f64, Refusal> {
    let field = row.get(key).ok_or_else(|| {
        invalid_input(format!(
            "line {}: [[{}]] missing required key '{key}'",
            row.line, row.table
        ))
    })?;
    val_to_f64(&field.value, key)
}

pub(super) fn row_opt_f64(row: &TomlRow, key: &str) -> Result<Option<f64>, Refusal> {
    match row.get(key) {
        Some(f) => val_to_f64(&f.value, key).map(Some),
        None => Ok(None),
    }
}

pub(super) fn row_req_u64(row: &TomlRow, key: &str) -> Result<u64, Refusal> {
    let field = row.get(key).ok_or_else(|| {
        invalid_input(format!(
            "line {}: [[{}]] missing required key '{key}'",
            row.line, row.table
        ))
    })?;
    val_to_u64(&field.value, key)
}

pub(super) fn row_opt_u64(row: &TomlRow, key: &str) -> Result<Option<u64>, Refusal> {
    match row.get(key) {
        Some(f) => val_to_u64(&f.value, key).map(Some),
        None => Ok(None),
    }
}

pub(super) fn row_opt_i64(row: &TomlRow, key: &str) -> Result<Option<i64>, Refusal> {
    match row.get(key).map(|f| &f.value) {
        Some(TomlValue::Int(i)) => Ok(Some(*i)),
        Some(_) => Err(invalid_input(format!(
            "line {}: [[{}]].{key} must be an integer",
            row.line, row.table
        ))),
        None => Ok(None),
    }
}

pub(super) fn row_req_bool(row: &TomlRow, key: &str) -> Result<bool, Refusal> {
    let s = row_req_str(row, key)?;
    str_to_bool(s, key)
}

pub(super) fn row_opt_bool(row: &TomlRow, key: &str, default: bool) -> Result<bool, Refusal> {
    match row_opt_str(row, key)? {
        Some(s) => str_to_bool(s, key),
        None => Ok(default),
    }
}

pub(super) fn parse_f64_csv(raw: &str, key: &str) -> Result<Vec<f64>, Refusal> {
    let mut out = Vec::new();
    for part in raw.split(',') {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            return Err(invalid_input(format!("empty numeric entry in '{key}'")));
        }
        let v = trimmed
            .parse::<f64>()
            .map_err(|_| invalid_input(format!("invalid decimal '{trimmed}' in '{key}'")))?;
        if !v.is_finite() {
            return Err(invalid_input(format!("non-finite number in '{key}'")));
        }
        out.push(v);
    }
    if out.is_empty() {
        return Err(invalid_input(format!(
            "'{key}' must contain at least one number"
        )));
    }
    Ok(out)
}

pub(super) fn parse_u64_csv(raw: &str, key: &str) -> Result<Vec<u64>, Refusal> {
    let mut out = Vec::new();
    for part in raw.split(',') {
        let trimmed = part.trim();
        let v = trimmed.parse::<u64>().map_err(|_| {
            invalid_input(format!("invalid unsigned integer '{trimmed}' in '{key}'"))
        })?;
        out.push(v);
    }
    if out.is_empty() {
        return Err(invalid_input(format!(
            "'{key}' must contain at least one integer"
        )));
    }
    Ok(out)
}

fn val_to_f64(value: &TomlValue, key: &str) -> Result<f64, Refusal> {
    let v = match value {
        TomlValue::Int(i) => *i as f64,
        TomlValue::Str(s) => s.trim().parse::<f64>().map_err(|_| {
            invalid_input(format!(
                "'{key}' must be a finite decimal string or integer"
            ))
        })?,
    };
    if !v.is_finite() {
        return Err(invalid_input(format!("'{key}' must be finite")));
    }
    Ok(v)
}

fn val_to_u64(value: &TomlValue, key: &str) -> Result<u64, Refusal> {
    match value {
        TomlValue::Int(i) if *i >= 0 => Ok(*i as u64),
        _ => Err(invalid_input(format!(
            "'{key}' must be a non-negative integer"
        ))),
    }
}

fn str_to_bool(raw: &str, key: &str) -> Result<bool, Refusal> {
    match raw {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(invalid_input(format!(
            "'{key}' must be \"true\" or \"false\", got '{other}'"
        ))),
    }
}

/// Deterministic JSON number encoding (normalizes `-0.0` to `0`, maps non-finite to `null`).
pub(super) fn fmt_f64(v: f64) -> String {
    if !v.is_finite() {
        "null".to_string()
    } else if v == 0.0 {
        "0".to_string()
    } else {
        format!("{v}")
    }
}

pub(super) fn fmt_opt_f64(v: Option<f64>) -> String {
    v.map_or_else(|| "null".to_string(), fmt_f64)
}

pub(super) fn fmt_str_array(items: &[String]) -> String {
    let inner = items.iter().map(|s| js(s)).collect::<Vec<_>>().join(",");
    format!("[{inner}]")
}

pub(super) fn fmt_f64_array(items: &[f64]) -> String {
    let inner = items
        .iter()
        .map(|&v| fmt_f64(v))
        .collect::<Vec<_>>()
        .join(",");
    format!("[{inner}]")
}

pub(super) fn evidence_class_str(e: EvidenceClass) -> &'static str {
    match e {
        EvidenceClass::Measured => "measured",
        EvidenceClass::Derived => "derived",
        EvidenceClass::ModelledCalibrated => "modelled_calibrated",
        EvidenceClass::ModelledUncalibrated => "modelled_uncalibrated",
        EvidenceClass::Elicited => "elicited",
        EvidenceClass::Transferred { .. } => "transferred",
        EvidenceClass::Assumed => "assumed",
        EvidenceClass::Assertion { .. } => "assertion",
    }
}

pub(super) fn parse(words: &[String]) -> Result<SliceInput, String> {
    parse_slice_args(words, "geotech", "tarp", USAGE)
}

fn tarp_state_str(s: TarpState) -> &'static str {
    match s {
        TarpState::NotTriggered => "not_triggered",
        TarpState::Triggered => "triggered",
        TarpState::Indeterminate => "indeterminate",
    }
}

fn tarp_level_str(l: TarpLevel) -> &'static str {
    match l {
        TarpLevel::Normal => "normal",
        TarpLevel::Level1 => "level_1",
        TarpLevel::Level2 => "level_2",
        TarpLevel::Level3 => "level_3",
    }
}

fn lem_method_str(m: LemMethod) -> &'static str {
    match m {
        LemMethod::BishopSimplified => "bishop_simplified",
        LemMethod::JanbuSimplified => "janbu_simplified",
        LemMethod::FelleniusOrdinary => "fellenius_ordinary",
    }
}

fn synthetic_inputs() -> (TarpEvaluationInput, LemSectionInput) {
    let tarp = TarpEvaluationInput {
        domain_id: "SYN-HW-EAST-01".to_string(),
        streams: vec![
            TarpStreamObservation {
                stream_id: "SSR-RADAR-01".to_string(),
                max_staleness_seconds: 3600,
                level1_threshold: Qty::new(2.0),
                level2_threshold: Qty::new(5.0),
                level3_threshold: Qty::new(10.0),
                trigger_below_threshold: false,
                reading: StreamReadingState::Observed {
                    value: Qty::new(1.4),
                    age_seconds: 900,
                },
            },
            TarpStreamObservation {
                stream_id: "VWP-EAST-102".to_string(),
                max_staleness_seconds: 7200,
                level1_threshold: Qty::new(180.0),
                level2_threshold: Qty::new(240.0),
                level3_threshold: Qty::new(300.0),
                trigger_below_threshold: false,
                reading: StreamReadingState::Observed {
                    value: Qty::new(145.0),
                    age_seconds: 1200,
                },
            },
        ],
        antecedent_rainfall: Some(AntecedentRainfallObservation {
            window_days: 7,
            cumulative_mm: Some(Qty::new(24.5)),
            age_seconds: 1800,
            max_staleness_seconds: 86_400,
            level1_mm: Qty::new(50.0),
            level2_mm: Qty::new(90.0),
            level3_mm: Qty::new(140.0),
        }),
        creep_claim: Some(CreepDecelerationClaim {
            assumed_deceleration: false,
            registered_forecast_id: None,
        }),
    };
    let lem = LemSectionInput {
        sector_id: "SYN-HW-EAST-01".to_string(),
        method: LemMethod::BishopSimplified,
        pore_pressure_provenance: PorePressureProvenance::PiezometerEvidence {
            stream_ids: vec!["VWP-EAST-102".to_string(), "VWP-EAST-103".to_string()],
        },
        strength_card: None,
        piezometer_ids: vec!["VWP-EAST-102".to_string(), "VWP-EAST-103".to_string()],
        piezometer_u_kpa: vec![Qty::new(45.0), Qty::new(60.0)],
        slices: vec![
            SliceSpec {
                width_m: Qty::new(10.0),
                weight_kn_per_m: Qty::new(1800.0),
                base_angle_deg: Qty::new(12.0),
                cohesion_kpa: Qty::new(38.0),
                phi_prime_deg: Qty::new(31.0),
                piezometer_weights: vec![Qty::new(0.8), Qty::new(0.2)],
            },
            SliceSpec {
                width_m: Qty::new(10.0),
                weight_kn_per_m: Qty::new(2600.0),
                base_angle_deg: Qty::new(24.0),
                cohesion_kpa: Qty::new(38.0),
                phi_prime_deg: Qty::new(31.0),
                piezometer_weights: vec![Qty::new(0.5), Qty::new(0.5)],
            },
            SliceSpec {
                width_m: Qty::new(10.0),
                weight_kn_per_m: Qty::new(2100.0),
                base_angle_deg: Qty::new(36.0),
                cohesion_kpa: Qty::new(38.0),
                phi_prime_deg: Qty::new(31.0),
                piezometer_weights: vec![Qty::new(0.2), Qty::new(0.8)],
            },
        ],
    };
    (tarp, lem)
}

fn parse_worksheet(
    doc: &TomlDoc,
) -> Result<(TarpEvaluationInput, Option<LemSectionInput>), Refusal> {
    let domain_id = top_req_str(doc, "domain_id")?.to_string();
    let mut streams = Vec::new();
    for row in doc.rows_of("stream") {
        let reading_state = row_req_str(row, "reading_state")?;
        let reading = match reading_state {
            "observed" => StreamReadingState::Observed {
                value: Qty::new(row_req_f64(row, "value")?),
                age_seconds: row_req_u64(row, "age_seconds")?,
            },
            "missing" => StreamReadingState::MissingOrOffline {
                reason: row_req_str(row, "reason")?.to_string(),
            },
            "conflicted" => StreamReadingState::Conflicted {
                values: parse_f64_csv(row_req_str(row, "values_csv")?, "values_csv")?
                    .into_iter()
                    .map(Qty::new)
                    .collect(),
                detail: row_req_str(row, "reason")?.to_string(),
            },
            other => {
                return Err(invalid_input(format!(
                    "unknown [[stream]].reading_state '{other}' (expected observed|missing|conflicted)"
                )));
            }
        };
        streams.push(TarpStreamObservation {
            stream_id: row_req_str(row, "stream_id")?.to_string(),
            max_staleness_seconds: row_req_u64(row, "max_staleness_seconds")?,
            level1_threshold: Qty::new(row_req_f64(row, "level1_threshold")?),
            level2_threshold: Qty::new(row_req_f64(row, "level2_threshold")?),
            level3_threshold: Qty::new(row_req_f64(row, "level3_threshold")?),
            trigger_below_threshold: row_opt_bool(row, "trigger_below_threshold", false)?,
            reading,
        });
    }
    let tarp = TarpEvaluationInput {
        domain_id: domain_id.clone(),
        streams,
        antecedent_rainfall: None,
        creep_claim: None,
    };

    let slice_rows: Vec<&TomlRow> = doc.rows_of("slice").collect();
    if slice_rows.is_empty() {
        return Ok((tarp, None));
    }
    let method = match top_opt_str(doc, "lem_method")?.unwrap_or("bishop_simplified") {
        "bishop_simplified" => LemMethod::BishopSimplified,
        "janbu_simplified" => LemMethod::JanbuSimplified,
        "fellenius_ordinary" => LemMethod::FelleniusOrdinary,
        other => {
            return Err(invalid_input(format!(
                "unknown lem_method '{other}' (expected bishop_simplified|janbu_simplified|fellenius_ordinary)"
            )));
        }
    };
    let piezo_ids: Vec<String> = top_req_str(doc, "piezometer_ids_csv")?
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let piezo_u = parse_f64_csv(
        top_req_str(doc, "piezometer_u_kpa_csv")?,
        "piezometer_u_kpa_csv",
    )?
    .into_iter()
    .map(Qty::new)
    .collect();
    let provenance = match top_req_str(doc, "pore_pressure_provenance")? {
        "piezometer_evidence" => PorePressureProvenance::PiezometerEvidence {
            stream_ids: piezo_ids.clone(),
        },
        "attested_assumption" => PorePressureProvenance::AttestedAssumption {
            attestation_ref: top_req_str(doc, "attestation_ref")?.to_string(),
        },
        "missing" => PorePressureProvenance::Missing,
        other => {
            return Err(invalid_input(format!(
                "unknown pore_pressure_provenance '{other}' (expected piezometer_evidence|attested_assumption|missing)"
            )));
        }
    };
    let mut slices = Vec::with_capacity(slice_rows.len());
    for row in slice_rows {
        slices.push(SliceSpec {
            width_m: Qty::new(row_req_f64(row, "width_m")?),
            weight_kn_per_m: Qty::new(row_req_f64(row, "weight_kn_per_m")?),
            base_angle_deg: Qty::new(row_req_f64(row, "base_angle_deg")?),
            cohesion_kpa: Qty::new(row_req_f64(row, "cohesion_kpa")?),
            phi_prime_deg: Qty::new(row_req_f64(row, "phi_prime_deg")?),
            piezometer_weights: parse_f64_csv(
                row_req_str(row, "piezometer_weights_csv")?,
                "piezometer_weights_csv",
            )?
            .into_iter()
            .map(Qty::new)
            .collect(),
        });
    }
    Ok((
        tarp,
        Some(LemSectionInput {
            sector_id: domain_id,
            method,
            pore_pressure_provenance: provenance,
            strength_card: None,
            piezometer_ids: piezo_ids,
            piezometer_u_kpa: piezo_u,
            slices,
        }),
    ))
}

pub(super) fn execute(input: &SliceInput, root: &Path) -> Envelope {
    let (mode, source_json, tarp_in, lem_in) = match input {
        SliceInput::Synthetic => {
            let (t, l) = synthetic_inputs();
            ("synthetic", "null".to_string(), t, Some(l))
        }
        SliceInput::Worksheet(path) => {
            match load_worksheet(root, path, "geotech worksheet", SCHEMA)
                .and_then(|(doc, src)| parse_worksheet(&doc).map(|(t, l)| (src, t, l)))
            {
                Ok((src, t, l)) => ("worksheet", src, t, l),
                Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
            }
        }
    };

    let tarp_rep = match evaluate_tarp(&tarp_in) {
        Ok(r) => r,
        Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
    };
    let lem_rep = match lem_in {
        Some(ref l) => match solve_lem_section(l) {
            Ok(r) => Some(r),
            Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
        },
        None => None,
    };

    let obligation_json = match &tarp_rep.obligation {
        Some(o) => format!(
            "{{\"obligation_id\":{},\"state\":{},\"level\":{},\"reasons\":{},\"refusal_code\":{}}}",
            js(&o.obligation_id),
            js(tarp_state_str(o.state)),
            js(tarp_level_str(o.level)),
            fmt_str_array(&o.reasons),
            o.refusal_code.map_or_else(|| "null".to_string(), js),
        ),
        None => "null".to_string(),
    };
    let lem_json = match &lem_rep {
        Some(l) => {
            let jac: Vec<f64> = l.jacobian_dfos_du.iter().map(|q| q.value()).collect();
            let naive: Vec<f64> = l.naive_explicit_dfos_du.iter().map(|q| q.value()).collect();
            format!(
                "{{\"sector_id\":{},\"method\":{},\"fos\":{},\"iterations\":{},\"driving_term\":{},\"min_m_alpha\":{},\"piezometer_ids\":{},\"jacobian_dfos_du\":{},\"naive_explicit_dfos_du\":{},\"digest_hex\":{}}}",
                js(&l.sector_id),
                js(lem_method_str(l.method)),
                fmt_f64(l.fos.value()),
                l.iterations,
                fmt_f64(l.driving_term.value()),
                fmt_f64(l.min_m_alpha.value()),
                fmt_str_array(&l.piezometer_ids),
                fmt_f64_array(&jac),
                fmt_f64_array(&naive),
                js(&l.digest_hex),
            )
        }
        None => "null".to_string(),
    };

    let payload = format!(
        "{{\"schema\":{},\"mode\":{},\"source\":{source_json},\"tarp\":{{\"domain_id\":{},\"state\":{},\"level\":{},\"escalates_notification\":{},\"triggered_streams\":{},\"stale_or_missing_streams\":{},\"conflicted_streams\":{},\"obligation\":{obligation_json},\"digest_hex\":{}}},\"lem\":{lem_json}}}",
        js(SCHEMA),
        js(mode),
        js(&tarp_rep.domain_id),
        js(tarp_state_str(tarp_rep.state)),
        js(tarp_level_str(tarp_rep.level)),
        tarp_rep.escalates_notification,
        fmt_str_array(&tarp_rep.triggered_streams),
        fmt_str_array(&tarp_rep.stale_or_missing_streams),
        fmt_str_array(&tarp_rep.conflicted_streams),
        js(&tarp_rep.digest_hex),
    );
    let mut md = format!(
        "# Highwall TARP & LEM (`{}`)\n\n- Mode: `{mode}`\n- TARP state: `{}` (`{}`)\n- Escalates notification: `{}`\n- TARP digest: `{}`\n",
        tarp_rep.domain_id,
        tarp_state_str(tarp_rep.state),
        tarp_level_str(tarp_rep.level),
        tarp_rep.escalates_notification,
        tarp_rep.digest_hex,
    );
    if let Some(l) = &lem_rep {
        let _ = writeln!(
            md,
            "- LEM ({}) FoS: `{}` ({} iterations, digest `{}`)",
            lem_method_str(l.method),
            fmt_f64(l.fos.value()),
            l.iterations,
            l.digest_hex,
        );
    }
    let _ = writeln!(md, "\n{NO_CLAIM}");

    let mut env = Envelope::ok(VERB, payload, default_next_actions());
    env.certificate = Some(tarp_rep.digest_hex);
    env.no_claim = Some(NO_CLAIM);
    env.rendered_markdown = Some(md);
    env
}
