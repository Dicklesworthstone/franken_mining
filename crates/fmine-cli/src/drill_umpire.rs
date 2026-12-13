//! DESIGN (`NB-23.6`, `bd-s7mp.6`, plan §12.3–§12.4): source-bound umpire inter-laboratory
//! Reduced Major Axis (RMA) & DerSimonian–Laird hierarchical batch mixed-effects bias diagnostics
//! wired directly to `fmine_qaqc::umpire::evaluate_umpire_bias`.
//! Determinism: BitwisePortable (ordered `BTreeMap`/`BTreeSet`, canonical `UMPR` v1 BLAKE3 digest).
//!
//! No-claim boundary (`INV-002`, `INV-006`, `G-CENS`, `PO-CORE-3`): evaluates declared synthetic or
//! worksheet primary-vs-umpire assay pairs only. Censor bounds (`<DL` / `>UL`) are never substituted
//! with `DL/2`. Outputs stay `ModelledUncalibrated` (`calibrated = false`) and carry zero reserve
//! disclosure, assay release, custody, geotechnical signoff, compliance, or execution authority.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_drill::records::{AssayMethod, AssayValue, SampleType};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_qaqc::umpire::{UmpireBiasReport, UmpirePair, UmpirePolicy, evaluate_umpire_bias};
use fmine_registry::toml_subset::{TomlField, TomlValue, parse_subset};
use fmine_units::Qty;

use crate::geotech::{SliceInput, default_next_actions, evidence_class_str, fmt_f64};
use crate::{Envelope, json_string as js, worksheet_input};

pub const VERB: &str = "drill umpire";
pub const USAGE: &str = "drill umpire (--synthetic | --input <umpire.toml>)";
pub const SCHEMA: &str = "fmine.drill-umpire.v1";
pub const NO_CLAIM: &str = "Evaluates declared synthetic or source-bound primary-vs-umpire assay pairs via Reduced Major Axis (RMA) and DerSimonian-Laird hierarchical batch mixed-effects models only. Censored readings (<DL / >UL) are excluded without DL/2 substitution (G-CENS). Outputs remain ModelledUncalibrated (calibrated=false) and supply no assay release, lab accreditation, mineral reserve disclosure, geotechnical signoff, regulatory compliance, or execution authority (INV-002, INV-006).";
pub const ROBOT_DOCS_JSON: &str = concat!(
    r#"{"schema":"fmine.drill-umpire.v1","#,
    r#""command":"drill umpire (--synthetic | --input <umpire.toml>)","#,
    r#""input":"Either --synthetic or a quoted-string TOML worksheet (<= 1 MiB) with 3..4096 [[pair]] rows and unique sample_id values","#,
    r#""top_fields":["schema","primary_lab","umpire_lab","analyte","primary_method","umpire_method","grade_band","evidence_lane","omitted_uncertainty","confidence_level","max_relative_mass_diff","allow_different_methods"],"#,
    r#""pair_fields":["sample_id","batch_id","primary","umpire","primary_sample_type?","umpire_sample_type?","primary_mass_g?","umpire_mass_g?"],"#,
    r#""methods":["fa_aas","fa_grav","screen_fa","photon","leachwell","bleg","4a_icpms","4a_icpoes","aqua_regia"],"#,
    r#""sample_types":["whole_core","half_core","quarter_core","rc_split","blasthole_cone","blasthole_full","qc_material"],"#,
    r#""censoring":"Explicit mass fractions in [0, 1], or '<limit' (below detection) / '>limit' (above upper); censored pairs are counted and excluded without DL/2 substitution (G-CENS)","#,
    r#""output":"RMA structural slope/intercept with Student-t CIs alongside attenuated OLS comparison, DerSimonian-Laird pooled RE bias, heterogeneity I^2 and tau, new-batch prediction interval, per-batch EB posteriors, UMPR v1 BLAKE3 digest, and all INV-002 authority flags false","#,
    r#""example":"tests/drill/umpire_pairs.toml","#,
    r#""side_effect":"Read-only; no assay, lab accreditation, custody, or authority records are written"}"#,
);

const MAX_BYTES: u64 = 1024 * 1024;
const MAX_PAIRS: usize = 4096;

#[inline]
fn canon_bits(v: f64) -> u64 {
    if v == 0.0 {
        0.0_f64.to_bits()
    } else {
        v.to_bits()
    }
}

fn invalid(detail: impl Into<String>) -> Refusal {
    Refusal::new(
        RefusalCode::SourceCellUnusable208,
        format!("drill umpire declaration: {}", detail.into()),
    )
}

pub fn parse(args: &[String]) -> Result<SliceInput, String> {
    let err = || format!("expected 'fmine {USAGE}'");
    if args.first().map(String::as_str) != Some("drill")
        || args.get(1).map(String::as_str) != Some("umpire")
    {
        return Err(err());
    }
    match args.len() {
        3 if args[2] == "--synthetic" => Ok(SliceInput::Synthetic),
        4 if args[2] == "--input" && !args[3].trim().is_empty() && !args[3].starts_with("--") => {
            Ok(SliceInput::Worksheet(PathBuf::from(&args[3])))
        }
        _ => Err(err()),
    }
}

fn parse_method(code: &str, field: &str) -> Result<AssayMethod, Refusal> {
    match code {
        "fa_aas" => Ok(AssayMethod::FireAssayAas),
        "fa_grav" => Ok(AssayMethod::FireAssayGravimetric),
        "screen_fa" => Ok(AssayMethod::ScreenFireAssay),
        "photon" => Ok(AssayMethod::PhotonAssay),
        "leachwell" => Ok(AssayMethod::LeachWell),
        "bleg" => Ok(AssayMethod::Bleg),
        "4a_icpms" => Ok(AssayMethod::FourAcidIcpMs),
        "4a_icpoes" => Ok(AssayMethod::FourAcidIcpOes),
        "aqua_regia" => Ok(AssayMethod::AquaRegia),
        other => Err(invalid(format!(
            "unknown {field} '{other}' (expected fa_aas|fa_grav|screen_fa|photon|leachwell|bleg|4a_icpms|4a_icpoes|aqua_regia)"
        ))),
    }
}

fn parse_sample_type(code: &str, field: &str) -> Result<SampleType, Refusal> {
    match code {
        "whole_core" => Ok(SampleType::WholeCore),
        "half_core" => Ok(SampleType::HalfCore),
        "quarter_core" => Ok(SampleType::QuarterCore),
        "rc_split" => Ok(SampleType::RcSplit),
        "blasthole_cone" => Ok(SampleType::BlastholeCone),
        "blasthole_full" => Ok(SampleType::BlastholeFull),
        "qc_material" => Ok(SampleType::QcMaterial),
        other => Err(invalid(format!(
            "unknown {field} '{other}' (expected whole_core|half_core|quarter_core|rc_split|blasthole_cone|blasthole_full|qc_material)"
        ))),
    }
}

fn parse_finite_number(token: &str, key: &str) -> Result<f64, Refusal> {
    let val = token
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| {
            invalid(format!(
                "{key} must be a finite numeric string, got '{token}'"
            ))
        })?;
    let nonzero_mantissa = token
        .split(['e', 'E'])
        .next()
        .is_some_and(|m| m.bytes().any(|b| matches!(b, b'1'..=b'9')));
    if val == 0.0 && nonzero_mantissa {
        return Err(invalid(format!("{key} underflowed to zero from '{token}'")));
    }
    Ok(if val == 0.0 { 0.0 } else { val })
}

fn parse_assay_value(token: &str, key: &str) -> Result<AssayValue, Refusal> {
    if let Some(rest) = token.strip_prefix('<') {
        let lim = parse_finite_number(rest.trim(), key)?;
        if lim <= 0.0 || lim > 1.0 {
            return Err(invalid(format!(
                "{key} detection limit {lim} must lie in (0, 1]"
            )));
        }
        Ok(AssayValue::BelowDetection {
            limit: Qty::new(lim),
        })
    } else if let Some(rest) = token.strip_prefix('>') {
        let lim = parse_finite_number(rest.trim(), key)?;
        if lim <= 0.0 || lim > 1.0 {
            return Err(invalid(format!(
                "{key} upper limit {lim} must lie in (0, 1]"
            )));
        }
        Ok(AssayValue::AboveUpper {
            limit: Qty::new(lim),
        })
    } else {
        if token.starts_with('-') {
            return Err(invalid(format!(
                "{key} mass fraction cannot be negative, got '{token}'"
            )));
        }
        let mf = parse_finite_number(token, key)?;
        if !(0.0..=1.0).contains(&mf) {
            return Err(invalid(format!(
                "{key} mass fraction {mf} must lie in [0, 1]"
            )));
        }
        Ok(AssayValue::Measured {
            mass_fraction: Qty::new(mf),
        })
    }
}

fn parse_bool_str(token: &str, key: &str) -> Result<bool, Refusal> {
    match token {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(invalid(format!(
            "{key} must be 'true' or 'false', got '{other}'"
        ))),
    }
}

fn extract_fields<'a>(
    values: &'a [TomlField],
    required: &[&str],
    optional: &[&str],
) -> Result<BTreeMap<&'a str, &'a str>, Refusal> {
    let mut map = BTreeMap::new();
    for field in values {
        let key = field.key.as_str();
        if !required.contains(&key) && !optional.contains(&key) {
            return Err(invalid(format!(
                "unknown field '{key}' at line {}",
                field.line
            )));
        }
        let TomlValue::Str(val) = &field.value else {
            return Err(invalid(format!(
                "field '{key}' at line {} must be a quoted string",
                field.line
            )));
        };
        if val.is_empty()
            || val.trim() != val
            || val.len() > 4096
            || val.chars().any(char::is_control)
        {
            return Err(invalid(format!(
                "field '{key}' at line {} must be nonempty bounded text without surrounding whitespace or control characters",
                field.line
            )));
        }
        if map.insert(key, val.as_str()).is_some() {
            return Err(invalid(format!(
                "duplicate field '{key}' at line {}",
                field.line
            )));
        }
    }
    for &req in required {
        if !map.contains_key(req) {
            return Err(invalid(format!("missing required field '{req}'")));
        }
    }
    Ok(map)
}

#[derive(Debug)]
struct UmpireDeclaration {
    evidence_lane: String,
    omitted_uncertainty: String,
    pairs: Vec<UmpirePair>,
    policy: UmpirePolicy,
}

fn parse_worksheet(text: &str) -> Result<UmpireDeclaration, Refusal> {
    let doc = parse_subset(text).map_err(|e| invalid(e.to_string()))?;
    let top = extract_fields(
        &doc.top,
        &[
            "schema",
            "primary_lab",
            "umpire_lab",
            "analyte",
            "primary_method",
            "umpire_method",
            "grade_band",
            "evidence_lane",
            "omitted_uncertainty",
            "confidence_level",
            "max_relative_mass_diff",
            "allow_different_methods",
        ],
        &[],
    )?;
    if top["schema"] != SCHEMA {
        return Err(invalid(format!(
            "schema must be '{SCHEMA}', got '{}'",
            top["schema"]
        )));
    }
    if !matches!(top["evidence_lane"], "synthetic" | "internal") {
        return Err(invalid(format!(
            "evidence_lane must be 'synthetic' or 'internal', got '{}'",
            top["evidence_lane"]
        )));
    }
    let primary_method = parse_method(top["primary_method"], "primary_method")?;
    let umpire_method = parse_method(top["umpire_method"], "umpire_method")?;
    let policy = UmpirePolicy {
        confidence_level: Qty::new(parse_finite_number(
            top["confidence_level"],
            "confidence_level",
        )?),
        max_relative_mass_diff: Qty::new(parse_finite_number(
            top["max_relative_mass_diff"],
            "max_relative_mass_diff",
        )?),
        allow_different_methods: parse_bool_str(
            top["allow_different_methods"],
            "allow_different_methods",
        )?,
    };
    if doc.rows.len() > MAX_PAIRS {
        return Err(invalid(format!(
            "at most {MAX_PAIRS} [[pair]] rows supported, got {}",
            doc.rows.len()
        )));
    }
    let mut pairs = Vec::with_capacity(doc.rows.len());
    let mut seen_ids = BTreeSet::new();
    for row in &doc.rows {
        if row.table != "pair" {
            return Err(invalid(format!(
                "unknown table '[[{}]]' at line {} (expected [[pair]])",
                row.table, row.line
            )));
        }
        let f = extract_fields(
            &row.fields,
            &["sample_id", "batch_id", "primary", "umpire"],
            &[
                "primary_sample_type",
                "umpire_sample_type",
                "primary_mass_g",
                "umpire_mass_g",
            ],
        )?;
        let sid = f["sample_id"];
        if sid.len() > 256 || !seen_ids.insert(sid) {
            return Err(invalid(format!(
                "duplicate or overlong sample_id '{sid}' at line {}",
                row.line
            )));
        }
        let primary = parse_assay_value(f["primary"], "primary")?;
        let umpire = parse_assay_value(f["umpire"], "umpire")?;
        let primary_sample_type = match f.get("primary_sample_type") {
            Some(&code) => Some(parse_sample_type(code, "primary_sample_type")?),
            None => None,
        };
        let umpire_sample_type = match f.get("umpire_sample_type") {
            Some(&code) => Some(parse_sample_type(code, "umpire_sample_type")?),
            None => None,
        };
        let primary_mass_g = match f.get("primary_mass_g") {
            Some(&tok) => Some(Qty::new(parse_finite_number(tok, "primary_mass_g")?)),
            None => None,
        };
        let umpire_mass_g = match f.get("umpire_mass_g") {
            Some(&tok) => Some(Qty::new(parse_finite_number(tok, "umpire_mass_g")?)),
            None => None,
        };
        pairs.push(UmpirePair {
            sample_id: sid.to_string(),
            batch_id: f["batch_id"].to_string(),
            primary_lab: top["primary_lab"].to_string(),
            umpire_lab: top["umpire_lab"].to_string(),
            analyte: top["analyte"].to_string(),
            primary_method,
            umpire_method,
            primary,
            umpire,
            primary_sample_type,
            umpire_sample_type,
            primary_mass_g,
            umpire_mass_g,
            grade_band: top["grade_band"].to_string(),
        });
    }
    Ok(UmpireDeclaration {
        evidence_lane: top["evidence_lane"].to_string(),
        omitted_uncertainty: top["omitted_uncertainty"].to_string(),
        pairs,
        policy,
    })
}

fn synthetic_declaration() -> UmpireDeclaration {
    // 15 synthetic primary-vs-umpire pulp pairs across 3 batches (14 uncensored + 1 <DL pair)
    // with planted structural slope ~1.05 and symmetric measurement noise exposing OLS attenuation.
    let raw_rows: [(&str, &str, Option<f64>, Option<f64>); 15] = [
        ("UMP-01", "B-01", Some(1.12e-6), Some(1.20e-6)),
        ("UMP-02", "B-01", Some(2.45e-6), Some(2.55e-6)),
        ("UMP-03", "B-01", Some(3.80e-6), Some(4.06e-6)),
        ("UMP-04", "B-01", Some(5.20e-6), Some(5.40e-6)),
        ("UMP-05", "B-01", Some(6.90e-6), Some(7.32e-6)),
        ("UMP-06", "B-02", Some(1.40e-6), Some(1.52e-6)),
        ("UMP-07", "B-02", Some(2.90e-6), Some(3.01e-6)),
        ("UMP-08", "B-02", Some(4.35e-6), Some(4.64e-6)),
        ("UMP-09", "B-02", Some(5.80e-6), Some(6.05e-6)),
        ("UMP-10", "B-02", Some(7.60e-6), Some(8.08e-6)),
        ("UMP-11", "B-03", Some(1.75e-6), Some(1.88e-6)),
        ("UMP-12", "B-03", Some(3.25e-6), Some(3.38e-6)),
        ("UMP-13", "B-03", Some(4.85e-6), Some(5.16e-6)),
        ("UMP-14", "B-03", Some(6.40e-6), Some(6.70e-6)),
        ("UMP-15", "B-03", None, Some(0.08e-6)),
    ];
    let pairs = raw_rows
        .into_iter()
        .map(|(sid, bid, p, u)| UmpirePair {
            sample_id: sid.to_string(),
            batch_id: bid.to_string(),
            primary_lab: "SYN-LAB-PRIMARY".to_string(),
            umpire_lab: "SYN-LAB-UMPIRE".to_string(),
            analyte: "Au".to_string(),
            primary_method: AssayMethod::FireAssayAas,
            umpire_method: AssayMethod::FireAssayAas,
            primary: match p {
                Some(v) => AssayValue::Measured {
                    mass_fraction: Qty::new(v),
                },
                None => AssayValue::BelowDetection {
                    limit: Qty::new(5.0e-8),
                },
            },
            umpire: match u {
                Some(v) => AssayValue::Measured {
                    mass_fraction: Qty::new(v),
                },
                None => AssayValue::BelowDetection {
                    limit: Qty::new(5.0e-8),
                },
            },
            primary_sample_type: Some(SampleType::HalfCore),
            umpire_sample_type: Some(SampleType::HalfCore),
            primary_mass_g: Some(Qty::new(50.0)),
            umpire_mass_g: Some(Qty::new(50.0)),
            grade_band: "1_to_10_gpt".to_string(),
        })
        .collect();
    UmpireDeclaration {
        evidence_lane: "synthetic".to_string(),
        omitted_uncertainty: "Synthetic two-lab cohort; assumes homoscedastic pair-level errors and excludes pulp-preparation heterogeneity.".to_string(),
        pairs,
        policy: UmpirePolicy::default(),
    }
}

fn digest_report(
    rep: &UmpireBiasReport,
    decl: &UmpireDeclaration,
    source_sha: Option<&str>,
) -> String {
    let mut enc = Encoder::new_frame(*b"UMPR", 1);
    enc.put_str(&rep.primary_lab);
    enc.put_str(&rep.umpire_lab);
    enc.put_str(&rep.analyte);
    enc.put_str(&rep.grade_band);
    enc.put_str(&decl.evidence_lane);
    enc.put_str(&decl.omitted_uncertainty);
    if let Some(first) = decl.pairs.first() {
        enc.put_str(first.primary_method.code());
        enc.put_str(first.umpire_method.code());
    }
    enc.put_str(source_sha.unwrap_or("synthetic"));
    enc.put_u64(rep.input_pairs as u64);
    enc.put_u64(rep.valid_pairs as u64);
    enc.put_u64(rep.excluded_censored as u64);
    enc.put_u64(canon_bits(rep.confidence_level.value()));
    enc.put_u64(canon_bits(rep.rma.rma_slope.value()));
    enc.put_u64(canon_bits(rep.rma.rma_slope_ci_low.value()));
    enc.put_u64(canon_bits(rep.rma.rma_slope_ci_high.value()));
    enc.put_u8(u8::from(rep.rma.rma_slope_excludes_unity));
    enc.put_u64(canon_bits(rep.rma.rma_intercept.value()));
    enc.put_u64(canon_bits(rep.rma.rma_intercept_ci_low.value()));
    enc.put_u64(canon_bits(rep.rma.rma_intercept_ci_high.value()));
    enc.put_u8(u8::from(rep.rma.rma_intercept_excludes_zero));
    enc.put_u64(canon_bits(rep.rma.ols_slope.value()));
    enc.put_u64(canon_bits(rep.rma.ols_intercept.value()));
    enc.put_u64(canon_bits(rep.hierarchical.pooled_bias_re.value()));
    enc.put_u64(canon_bits(rep.hierarchical.bias_ci_low.value()));
    enc.put_u64(canon_bits(rep.hierarchical.bias_ci_high.value()));
    enc.put_u8(u8::from(rep.hierarchical.bias_excludes_zero));
    enc.put_u64(canon_bits(rep.hierarchical.between_batch_tau_sq.value()));
    enc.put_u64(canon_bits(
        rep.hierarchical.heterogeneity_i_squared_pct.value(),
    ));
    enc.put_u8(u8::from(rep.hierarchical.within_variance_pooled));
    enc.put_u64(rep.hierarchical.batches.len() as u64);
    for b in &rep.hierarchical.batches {
        enc.put_str(&b.batch_id);
        enc.put_u64(b.n_pairs as u64);
        enc.put_u64(canon_bits(b.raw_mean_diff.value()));
        enc.put_u64(canon_bits(b.shrinkage_weight.value()));
        enc.put_u64(canon_bits(b.posterior_mean_diff.value()));
        enc.put_u64(canon_bits(b.posterior_sd.value()));
    }
    blake3_hash(&enc.finish()).to_hex()
}

fn refused(r: Refusal) -> Envelope {
    let mut env = Envelope::refused(VERB, r, default_next_actions());
    env.no_claim = Some(NO_CLAIM);
    env
}

pub fn execute(input: &SliceInput, root: &Path) -> Envelope {
    let (mode, synthetic_fixture, source_json, source_sha, decl) = match input {
        SliceInput::Synthetic => (
            "synthetic",
            true,
            "null".to_string(),
            None,
            synthetic_declaration(),
        ),
        SliceInput::Worksheet(path) => {
            let (text, source) =
                match worksheet_input::read(&root.join(path), "umpire pairs", MAX_BYTES) {
                    Ok(v) => v,
                    Err(r) => return refused(r),
                };
            let sha_hex = fmine_core::Digest32(source.artifact_sha256).to_string();
            let src_json = worksheet_input::source_json(&source, text.len());
            let parsed = match parse_worksheet(&text) {
                Ok(d) => d,
                Err(r) => return refused(r),
            };
            ("worksheet", false, src_json, Some(sha_hex), parsed)
        }
    };

    let rep = match evaluate_umpire_bias(&decl.pairs, decl.policy) {
        Ok(r) => r,
        Err(e) => return refused(e.to_refusal()),
    };
    let digest_hex = digest_report(&rep, &decl, source_sha.as_deref());

    let batches_json = rep
        .hierarchical
        .batches
        .iter()
        .map(|b| {
            format!(
                "{{\"batch_id\":{},\"n_pairs\":{},\"raw_mean_diff\":{},\"within_se\":{},\"shrinkage_weight\":{},\"posterior_mean_diff\":{},\"posterior_sd\":{}}}",
                js(&b.batch_id),
                b.n_pairs,
                fmt_f64(b.raw_mean_diff.value()),
                fmt_f64(b.within_se.value()),
                fmt_f64(b.shrinkage_weight.value()),
                fmt_f64(b.posterior_mean_diff.value()),
                fmt_f64(b.posterior_sd.value()),
            )
        })
        .collect::<Vec<_>>()
        .join(",");

    let payload = format!(
        "{{\"schema\":{},\"mode\":{},\"synthetic_fixture\":{},\"evidence_lane\":{},\"omitted_uncertainty\":{},\"source\":{source_json},\"primary_lab\":{},\"umpire_lab\":{},\"analyte\":{},\"grade_band\":{},\"input_pairs\":{},\"valid_pairs\":{},\"excluded_censored\":{},\"confidence_level\":{},\"evidence_class\":{},\"calibrated\":{},\"reserve_disclosure_claim\":{},\"execution_authorized\":{},\"geotechnical_signoff\":{},\"regulatory_compliance_claim\":{},\"rma\":{{\"n_pairs\":{},\"primary_mean\":{},\"umpire_mean\":{},\"primary_sd\":{},\"umpire_sd\":{},\"pearson_r\":{},\"rma_slope\":{},\"rma_slope_se\":{},\"rma_slope_ci_low\":{},\"rma_slope_ci_high\":{},\"rma_slope_excludes_unity\":{},\"rma_intercept\":{},\"rma_intercept_se\":{},\"rma_intercept_ci_low\":{},\"rma_intercept_ci_high\":{},\"rma_intercept_excludes_zero\":{},\"ols_slope\":{},\"ols_intercept\":{},\"attenuation_ratio\":{}}},\"hierarchical\":{{\"batch_count\":{},\"pooled_bias_fe\":{},\"pooled_bias_re\":{},\"pooled_se_re\":{},\"cochran_q\":{},\"between_batch_tau_sq\":{},\"between_batch_tau\":{},\"heterogeneity_i_squared_pct\":{},\"bias_ci_low\":{},\"bias_ci_high\":{},\"bias_excludes_zero\":{},\"prediction_ci_low\":{},\"prediction_ci_high\":{},\"t_statistic\":{},\"p_two_sided\":{},\"within_variance_pooled\":{},\"batches\":[{batches_json}]}},\"digest_hex\":{}}}",
        js(SCHEMA),
        js(mode),
        synthetic_fixture,
        js(&decl.evidence_lane),
        js(&decl.omitted_uncertainty),
        js(&rep.primary_lab),
        js(&rep.umpire_lab),
        js(&rep.analyte),
        js(&rep.grade_band),
        rep.input_pairs,
        rep.valid_pairs,
        rep.excluded_censored,
        fmt_f64(rep.confidence_level.value()),
        js(evidence_class_str(rep.evidence_class)),
        rep.calibrated,
        rep.reserve_disclosure_claim(),
        rep.execution_authorized(),
        rep.geotechnical_signoff(),
        rep.regulatory_compliance_claim(),
        rep.rma.n_pairs,
        fmt_f64(rep.rma.primary_mean.value()),
        fmt_f64(rep.rma.umpire_mean.value()),
        fmt_f64(rep.rma.primary_sd.value()),
        fmt_f64(rep.rma.umpire_sd.value()),
        fmt_f64(rep.rma.pearson_r.value()),
        fmt_f64(rep.rma.rma_slope.value()),
        fmt_f64(rep.rma.rma_slope_se.value()),
        fmt_f64(rep.rma.rma_slope_ci_low.value()),
        fmt_f64(rep.rma.rma_slope_ci_high.value()),
        rep.rma.rma_slope_excludes_unity,
        fmt_f64(rep.rma.rma_intercept.value()),
        fmt_f64(rep.rma.rma_intercept_se.value()),
        fmt_f64(rep.rma.rma_intercept_ci_low.value()),
        fmt_f64(rep.rma.rma_intercept_ci_high.value()),
        rep.rma.rma_intercept_excludes_zero,
        fmt_f64(rep.rma.ols_slope.value()),
        fmt_f64(rep.rma.ols_intercept.value()),
        fmt_f64(rep.rma.attenuation_ratio.value()),
        rep.hierarchical.batch_count,
        fmt_f64(rep.hierarchical.pooled_bias_fe.value()),
        fmt_f64(rep.hierarchical.pooled_bias_re.value()),
        fmt_f64(rep.hierarchical.pooled_se_re.value()),
        fmt_f64(rep.hierarchical.cochran_q.value()),
        fmt_f64(rep.hierarchical.between_batch_tau_sq.value()),
        fmt_f64(rep.hierarchical.between_batch_tau.value()),
        fmt_f64(rep.hierarchical.heterogeneity_i_squared_pct.value()),
        fmt_f64(rep.hierarchical.bias_ci_low.value()),
        fmt_f64(rep.hierarchical.bias_ci_high.value()),
        rep.hierarchical.bias_excludes_zero,
        fmt_f64(rep.hierarchical.prediction_ci_low.value()),
        fmt_f64(rep.hierarchical.prediction_ci_high.value()),
        fmt_f64(rep.hierarchical.t_statistic.value()),
        fmt_f64(rep.hierarchical.p_two_sided.value()),
        rep.hierarchical.within_variance_pooled,
        js(&digest_hex),
    );

    let mut md = format!(
        "# Corebox Umpire Inter-Lab RMA & Batch Bias (`{}` vs `{}`)\n\n- Mode: `{mode}` | Lane: `{}` | Analyte: `{}` | Band: `{}`\n- Pairs: `{}` input, `{}` valid uncensored, `{}` censored excluded (G-CENS)\n- RMA slope: `{}` (CI `[{}, {}]`, excludes unity: `{}`) vs OLS slope `{}` (attenuation `|r| = {}`)\n- Pooled RE bias (umpire - primary): `{}` (CI `[{}, {}]`, prediction CI `[{}, {}]`, I² = `{}%`, τ = `{}`)\n- Digest: `{digest_hex}`\n",
        worksheet_input::markdown_cell(&rep.primary_lab),
        worksheet_input::markdown_cell(&rep.umpire_lab),
        worksheet_input::markdown_cell(&decl.evidence_lane),
        worksheet_input::markdown_cell(&rep.analyte),
        worksheet_input::markdown_cell(&rep.grade_band),
        rep.input_pairs,
        rep.valid_pairs,
        rep.excluded_censored,
        fmt_f64(rep.rma.rma_slope.value()),
        fmt_f64(rep.rma.rma_slope_ci_low.value()),
        fmt_f64(rep.rma.rma_slope_ci_high.value()),
        rep.rma.rma_slope_excludes_unity,
        fmt_f64(rep.rma.ols_slope.value()),
        fmt_f64(rep.rma.attenuation_ratio.value()),
        fmt_f64(rep.hierarchical.pooled_bias_re.value()),
        fmt_f64(rep.hierarchical.bias_ci_low.value()),
        fmt_f64(rep.hierarchical.bias_ci_high.value()),
        fmt_f64(rep.hierarchical.prediction_ci_low.value()),
        fmt_f64(rep.hierarchical.prediction_ci_high.value()),
        fmt_f64(rep.hierarchical.heterogeneity_i_squared_pct.value()),
        fmt_f64(rep.hierarchical.between_batch_tau.value()),
    );
    let _ = writeln!(md, "\n{NO_CLAIM}");

    let mut env = Envelope::ok(VERB, payload, default_next_actions());
    env.certificate = Some(digest_hex);
    env.no_claim = Some(NO_CLAIM);
    env.rendered_markdown = Some(md);
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|v| (*v).to_string()).collect()
    }

    #[test]
    fn drill_umpire_parses_replays_synthetic_and_refuses_bad_worksheets() {
        let syn = parse(&s(&["drill", "umpire", "--synthetic"])).expect("parse synthetic");
        assert_eq!(syn, SliceInput::Synthetic);
        assert!(parse(&s(&["drill", "umpire"])).is_err());
        assert!(parse(&s(&["drill", "umpire", "--bogus"])).is_err());

        let e1 = execute(&syn, Path::new("."));
        let e2 = execute(&syn, Path::new("."));
        assert_eq!(e1.status, "ok");
        assert_eq!(e1.exit_code, 0);
        assert_eq!(e1.payload_json, e2.payload_json);
        assert!(e1.payload_json.contains("\"synthetic_fixture\":true"));
        assert!(e1.payload_json.contains("\"excluded_censored\":1"));
        assert!(e1.payload_json.contains("\"calibrated\":false"));
        assert!(
            e1.payload_json
                .contains("\"evidence_class\":\"modelled_uncalibrated\"")
        );
        assert!(
            e1.payload_json
                .contains("\"reserve_disclosure_claim\":false")
        );
        assert!(e1.payload_json.contains("\"execution_authorized\":false"));
        assert!(e1.payload_json.contains("\"geotechnical_signoff\":false"));
        assert!(
            e1.payload_json
                .contains("\"regulatory_compliance_claim\":false")
        );

        // Planted negative control: mixed methods with allow_different_methods="false" refuses FMINE-REF-105.
        let bad_methods = concat!(
            "schema = \"fmine.drill-umpire.v1\"\n",
            "primary_lab = \"LAB-A\"\n",
            "umpire_lab = \"LAB-B\"\n",
            "analyte = \"Au\"\n",
            "primary_method = \"fa_aas\"\n",
            "umpire_method = \"photon\"\n",
            "grade_band = \"band1\"\n",
            "evidence_lane = \"synthetic\"\n",
            "omitted_uncertainty = \"none\"\n",
            "confidence_level = \"0.95\"\n",
            "max_relative_mass_diff = \"0.25\"\n",
            "allow_different_methods = \"false\"\n",
            "[[pair]]\nsample_id = \"S1\"\nbatch_id = \"B1\"\nprimary = \"0.000001\"\numpire = \"0.0000011\"\n",
            "[[pair]]\nsample_id = \"S2\"\nbatch_id = \"B1\"\nprimary = \"0.000002\"\numpire = \"0.0000022\"\n",
            "[[pair]]\nsample_id = \"S3\"\nbatch_id = \"B1\"\nprimary = \"0.000003\"\numpire = \"0.0000031\"\n",
        );
        let decl = parse_worksheet(bad_methods).expect("valid worksheet syntax");
        let err = evaluate_umpire_bias(&decl.pairs, decl.policy)
            .expect_err("mixed methods must refuse")
            .to_refusal();
        assert_eq!(err.code, RefusalCode::BasisMismatch105.as_str());

        // Duplicate sample_id and negative-zero assay tokens must refuse FMINE-REF-208.
        let dup_sid = bad_methods.replace("sample_id = \"S2\"", "sample_id = \"S1\"");
        let err_dup = parse_worksheet(&dup_sid).expect_err("duplicate sample_id must refuse");
        assert_eq!(err_dup.code, RefusalCode::SourceCellUnusable208.as_str());

        let neg_zero = bad_methods.replace("primary = \"0.000001\"", "primary = \"-0.0\"");
        let err_nz = parse_worksheet(&neg_zero).expect_err("-0.0 mass fraction must refuse");
        assert_eq!(err_nz.code, RefusalCode::SourceCellUnusable208.as_str());

        // Checked-in source-bound worksheet replay & missing-file refusal with NO_CLAIM.
        let ws_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("workspace root");
        let ws_in = parse(&s(&[
            "drill",
            "umpire",
            "--input",
            "tests/drill/umpire_pairs.toml",
        ]))
        .expect("parse worksheet");
        let w1 = execute(&ws_in, ws_root);
        let w2 = execute(&ws_in, ws_root);
        assert_eq!(w1.status, "ok");
        assert_eq!(w1.payload_json, w2.payload_json);
        assert!(w1.payload_json.contains("\"mode\":\"worksheet\""));
        assert!(w1.payload_json.contains("\"synthetic_fixture\":false"));
        assert!(w1.payload_json.contains("\"excluded_censored\":1"));
        assert!(w1.payload_json.contains("\"sha256\":\""));

        let missing = parse(&s(&[
            "drill",
            "umpire",
            "--input",
            "tests/drill/does_not_exist_umpire.toml",
        ]))
        .expect("parse missing worksheet");
        let m_env = execute(&missing, ws_root);
        assert_eq!(m_env.status, "refused");
        assert_eq!(m_env.no_claim, Some(NO_CLAIM));
    }
}
