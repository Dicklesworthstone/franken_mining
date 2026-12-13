//! Highwall geotechnical TARP and limit-equilibrium (LEM) CLI slice (`BD-9VSU` / `NB-12`).
//! Determinism: BitwisePortable
//!
//! No-claim boundary (`INV-002`): evaluates submitted TARP stream readings and Bishop/Janbu/Fellenius
//! slice inputs with analytical implicit-differentiation pore-pressure Jacobians (`∂FoS/∂u_k`).
//! Supplies zero geotechnical signoff, execution authorization, or regulatory compliance claim.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_geotech::gle::{
    GleSectionInput, GleSliceSpec, IntersliceFunction, ThrustLinePolicy, solve_gle_section,
};
use fmine_geotech::lem::{
    LemMethod, LemSectionInput, PorePressureProvenance, SliceSpec, solve_lem_section,
};
use fmine_geotech::stereonet::{
    DipOrientation, JointSetSpec, MAX_STEREONET_SAMPLES, PoleDistribution, StereonetKinematicInput,
    run_stereonet_kinematic_mc,
};
use fmine_geotech::tarp::{
    AntecedentRainfallObservation, CreepDecelerationClaim, StreamReadingState, TarpEvaluationInput,
    TarpLevel, TarpState, TarpStreamObservation, evaluate_tarp,
};
use fmine_registry::toml_subset::{TomlDoc, TomlRow, TomlValue, parse_subset};
use fmine_units::Qty;

use crate::{Envelope, NextAction, ROBOT_DOCS_WHY, json_string as js, worksheet_input};

pub(super) const VERB: &str = "geotech tarp";
pub(super) const USAGE: &str = "geotech tarp (--synthetic [--stereonet-samples <n>] | --input <worksheet.toml>) [--gle-method spencer|morgenstern-price]";
pub(super) const SCHEMA: &str = "fmine.geotech-tarp.v1";
pub(super) const MAX_WORKSHEET_BYTES: u64 = 131_072;

const NO_CLAIM: &str = "Evaluates declared synthetic or worksheet TARP, LEM/GLE, and 3D S2 stereographic kinematic inputs only. Supplies no geotechnical signoff, execution authorization, reserve classification, or regulatory compliance claim (INV-002).";

/// Parsed options for `fmine geotech tarp` (`BD-9VSU`, `NB-23.1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeotechOptions {
    pub input: SliceInput,
    pub gle_method: Option<IntersliceFunction>,
    pub stereonet_samples: Option<usize>,
}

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

pub(super) fn parse(words: &[String]) -> Result<GeotechOptions, String> {
    let err = || format!("expected 'fmine {USAGE}'");
    if words.first().map(String::as_str) != Some("geotech")
        || words.get(1).map(String::as_str) != Some("tarp")
    {
        return Err(err());
    }
    let mut input: Option<SliceInput> = None;
    let mut gle_method: Option<IntersliceFunction> = None;
    let mut stereonet_samples: Option<usize> = None;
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
            "--gle-method" => {
                if gle_method.is_some() {
                    return Err(err());
                }
                let val = words.get(i + 1).ok_or_else(err)?;
                gle_method = Some(match val.as_str() {
                    "spencer" => IntersliceFunction::Constant,
                    "morgenstern-price" => IntersliceFunction::HalfSine,
                    _ => return Err(err()),
                });
                i += 2;
            }
            "--stereonet-samples" => {
                if stereonet_samples.is_some() {
                    return Err(err());
                }
                let val = words.get(i + 1).ok_or_else(err)?;
                let n: usize = val.parse().map_err(|_| err())?;
                if n == 0 || n > MAX_STEREONET_SAMPLES {
                    return Err(format!(
                        "--stereonet-samples must be in 1..={MAX_STEREONET_SAMPLES}"
                    ));
                }
                stereonet_samples = Some(n);
                i += 2;
            }
            _ => return Err(err()),
        }
    }
    let input = input.ok_or_else(err)?;
    Ok(GeotechOptions {
        input,
        gle_method,
        stereonet_samples,
    })
}

fn gle_method_str(f: IntersliceFunction) -> &'static str {
    match f {
        IntersliceFunction::Constant => "spencer",
        IntersliceFunction::HalfSine => "morgenstern_price",
    }
}

fn lem_to_gle_input(lem: &LemSectionInput, func: IntersliceFunction) -> GleSectionInput {
    let deg_to_rad = core::f64::consts::PI / 180.0;
    let mut x_cur = 0.0_f64;
    let mut y_cur = 0.0_f64;
    let mut gle_slices = Vec::with_capacity(lem.slices.len());
    for (idx, s) in lem.slices.iter().enumerate() {
        let b = s.width_m.value();
        let (sin_a, cos_a) = fmine_core::det::sin_cos(s.base_angle_deg.value() * deg_to_rad);
        let tan_a = sin_a / cos_a;
        let x_mid = x_cur + 0.5 * b;
        let y_mid = y_cur + 0.5 * b * tan_a;
        let h_mid = (s.weight_kn_per_m.value() / (20.0 * b.max(1e-6))).max(1.0);
        let right_h = if idx + 1 == lem.slices.len() {
            0.0
        } else {
            h_mid
        };
        gle_slices.push(GleSliceSpec {
            x_mid_m: Qty::new(x_mid),
            width_m: s.width_m,
            y_base_m: Qty::new(y_mid),
            height_m: Qty::new(h_mid),
            right_interface_height_m: Qty::new(right_h),
            weight_kn_per_m: s.weight_kn_per_m,
            base_angle_deg: s.base_angle_deg,
            cohesion_kpa: s.cohesion_kpa,
            phi_prime_deg: s.phi_prime_deg,
            piezometer_weights: s.piezometer_weights.clone(),
        });
        x_cur += b;
        y_cur += b * tan_a;
    }
    GleSectionInput {
        sector_id: lem.sector_id.clone(),
        interslice_function: func,
        thrust_line_policy: ThrustLinePolicy::WithinSlice,
        pore_pressure_provenance: lem.pore_pressure_provenance.clone(),
        strength_card: lem.strength_card.clone(),
        moment_center_x_m: Qty::new(0.4 * x_cur),
        moment_center_y_m: Qty::new(y_cur + 0.8 * x_cur.max(10.0)),
        piezometer_ids: lem.piezometer_ids.clone(),
        piezometer_u_kpa: lem.piezometer_u_kpa.clone(),
        slices: gle_slices,
    }
}

fn synthetic_stereonet_input(domain_id: &str, sample_count: usize) -> StereonetKinematicInput {
    StereonetKinematicInput {
        domain_id: domain_id.to_string(),
        bench_face: DipOrientation {
            dip_deg: Qty::new(70.0),
            dip_dir_deg: Qty::new(90.0),
        },
        planar_lateral_limit_deg: Qty::new(20.0),
        toppling_lateral_limit_deg: Qty::new(20.0),
        decision_threshold_pof: Qty::new(0.20),
        declared_uu_allowance: Qty::new(0.05),
        joint_sets: vec![
            JointSetSpec {
                set_id: "J1-BEDDING".to_string(),
                distribution: PoleDistribution::Fisher {
                    mean_plane: DipOrientation {
                        dip_deg: Qty::new(48.0),
                        dip_dir_deg: Qty::new(60.0),
                    },
                    kappa: Qty::new(40.0),
                },
                friction_angle_deg: Qty::new(28.0),
            },
            JointSetSpec {
                set_id: "J2-CROSS".to_string(),
                distribution: PoleDistribution::Bingham {
                    mean_plane: DipOrientation {
                        dip_deg: Qty::new(56.0),
                        dip_dir_deg: Qty::new(130.0),
                    },
                    minor_axis_roll_deg: Qty::new(15.0),
                    concentration_a1: Qty::new(45.0),
                    concentration_a2: Qty::new(30.0),
                },
                friction_angle_deg: Qty::new(28.0),
            },
        ],
        sample_count,
        seed_root: 0x57E2_0023,
    }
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

pub(super) fn execute(opts: &GeotechOptions, root: &Path) -> Envelope {
    if matches!(opts.input, SliceInput::Worksheet(_)) && opts.stereonet_samples.is_some() {
        let mut env = Envelope::refused(
            VERB,
            invalid_input(
                "geotech tarp --stereonet-samples requires --synthetic (never silently substitute synthetic joint sets into a worksheet run)",
            ),
            default_next_actions(),
        );
        env.no_claim = Some(NO_CLAIM);
        return env;
    }
    let (mode, source_json, tarp_in, lem_in) = match &opts.input {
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
    let gle_rep = match (opts.gle_method, &lem_in) {
        (Some(func), Some(l)) => {
            let gle_in = lem_to_gle_input(l, func);
            match solve_gle_section(&gle_in) {
                Ok(r) => Some(r),
                Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
            }
        }
        _ => None,
    };
    let stereonet_rep = match opts.stereonet_samples {
        Some(n) => {
            let st_in = synthetic_stereonet_input(&tarp_rep.domain_id, n);
            match run_stereonet_kinematic_mc(&st_in) {
                Ok(r) => Some(r),
                Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
            }
        }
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
    let gle_json = match &gle_rep {
        Some(g) => {
            let df: Vec<f64> = g.jacobian_dfos_du.iter().map(|q| q.value()).collect();
            let dl: Vec<f64> = g.jacobian_dlambda_du.iter().map(|q| q.value()).collect();
            format!(
                "{{\"sector_id\":{},\"interslice_function\":{},\"fos\":{},\"lambda\":{},\"iterations\":{},\"force_residual_kn_per_m\":{},\"moment_residual_knm_per_m\":{},\"jacobian_dfos_du\":{},\"jacobian_dlambda_du\":{},\"geotechnical_signoff\":{},\"regulatory_compliance_claim\":{},\"execution_authorized\":{},\"digest_hex\":{}}}",
                js(&g.sector_id),
                js(gle_method_str(g.interslice_function)),
                fmt_f64(g.fos.value()),
                fmt_f64(g.lambda.value()),
                g.iterations,
                fmt_f64(g.force_residual_kn_per_m.value()),
                fmt_f64(g.moment_residual_knm_per_m.value()),
                fmt_f64_array(&df),
                fmt_f64_array(&dl),
                g.geotechnical_signoff,
                g.regulatory_compliance_claim,
                g.execution_authorized,
                js(&g.digest_hex),
            )
        }
        None => "null".to_string(),
    };
    let stereonet_json = match &stereonet_rep {
        Some(s) => format!(
            "{{\"domain_id\":{},\"synthetic_fixture\":true,\"sample_count\":{},\"seed_root\":{},\"planar_pof\":{},\"wedge_pof\":{},\"flexural_toppling_pof\":{},\"any_mode_pof\":{},\"any_mode_uu_flip_margin\":{},\"calibration_status\":{},\"evidence_class\":{},\"geotechnical_signoff\":{},\"regulatory_compliance_claim\":{},\"execution_authorized\":{},\"digest_hex\":{}}}",
            js(&s.domain_id),
            s.sample_count,
            s.seed_root,
            fmt_f64(s.planar.probability.value()),
            fmt_f64(s.wedge.probability.value()),
            fmt_f64(s.flexural_toppling.probability.value()),
            fmt_f64(s.any_kinematic_mode.probability.value()),
            fmt_f64(s.any_kinematic_mode.uu_flip_margin.value()),
            js(s.calibration_status),
            js(evidence_class_str(s.evidence_class)),
            s.geotechnical_signoff,
            s.regulatory_compliance_claim,
            s.execution_authorized,
            js(&s.digest_hex),
        ),
        None => "null".to_string(),
    };

    let payload = format!(
        "{{\"schema\":{},\"mode\":{},\"source\":{source_json},\"tarp\":{{\"domain_id\":{},\"state\":{},\"level\":{},\"escalates_notification\":{},\"triggered_streams\":{},\"stale_or_missing_streams\":{},\"conflicted_streams\":{},\"obligation\":{obligation_json},\"digest_hex\":{}}},\"lem\":{lem_json},\"gle\":{gle_json},\"stereonet\":{stereonet_json}}}",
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
    if let Some(g) = &gle_rep {
        let _ = writeln!(
            md,
            "- GLE ({}) FoS: `{}`, λ: `{}` ({} iterations, digest `{}`)",
            gle_method_str(g.interslice_function),
            fmt_f64(g.fos.value()),
            fmt_f64(g.lambda.value()),
            g.iterations,
            g.digest_hex,
        );
    }
    if let Some(s) = &stereonet_rep {
        let _ = writeln!(
            md,
            "- Stereonet S² MC (`{}` samples, `{}`): planar=`{}`, wedge=`{}`, toppling=`{}` (digest `{}`)",
            s.sample_count,
            s.calibration_status,
            fmt_f64(s.planar.probability.value()),
            fmt_f64(s.wedge.probability.value()),
            fmt_f64(s.flexural_toppling.probability.value()),
            s.digest_hex,
        );
    }
    let _ = writeln!(md, "\n{NO_CLAIM}");

    let mut env = Envelope::ok(VERB, payload, default_next_actions());
    env.certificate = Some(tarp_rep.digest_hex);
    env.no_claim = Some(NO_CLAIM);
    env.rendered_markdown = Some(md);
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geotech_tarp_gle_and_stereonet_flags_parse_and_replay_deterministically() {
        let words: Vec<String> = [
            "geotech",
            "tarp",
            "--synthetic",
            "--gle-method",
            "morgenstern-price",
            "--stereonet-samples",
            "500",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        let opts = parse(&words).expect("parse geotech flags");
        assert_eq!(opts.gle_method, Some(IntersliceFunction::HalfSine));
        assert_eq!(opts.stereonet_samples, Some(500));

        let env1 = execute(&opts, Path::new("."));
        let env2 = execute(&opts, Path::new("."));
        assert_eq!(env1.status, "ok");
        assert_eq!(env1.exit_code, 0);
        assert_eq!(env1.payload_json, env2.payload_json);
        assert!(
            env1.payload_json
                .contains("\"interslice_function\":\"morgenstern_price\"")
        );
        assert!(
            env1.payload_json
                .contains("\"calibration_status\":\"uncalibrated\"")
        );
        assert!(env1.payload_json.contains("\"geotechnical_signoff\":false"));
        assert!(
            env1.payload_json
                .contains("\"regulatory_compliance_claim\":false")
        );
        assert!(env1.payload_json.contains("\"execution_authorized\":false"));
        assert!(env1.payload_json.contains("\"synthetic_fixture\":true"));

        // Worksheet + --stereonet-samples must refuse fail-closed rather than substituting synthetic joint sets.
        let ws_words: Vec<String> = [
            "geotech",
            "tarp",
            "--input",
            "site_hw.toml",
            "--stereonet-samples",
            "200",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        let ws_opts = parse(&ws_words).expect("parse worksheet + stereonet");
        let ws_env = execute(&ws_opts, Path::new("."));
        assert_eq!(ws_env.status, "refused");
        assert_eq!(
            ws_env.refusal.as_ref().map(|r| r.code),
            Some("FMINE-REF-105")
        );
    }
}
