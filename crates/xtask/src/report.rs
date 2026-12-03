//! Runnable CLI runner for `fmine-report` (Phase A Adit: `BD-123`, `BD-124`, `bd-072`, `bd-265`):
//! - `from-spec`: renders a strict `fmine.report-spec.v1` TOML report through `fmine-report` under
//!   the authorized `FD-FMD-00` plain-Markdown fallback, checking every `Claim` via
//!   `ReportClaimEntry::from_claim` (enforcing `INV-007` clearance, `G-EXEC` §7.2 numeric
//!   suppression, canonical `claim_id` integrity, `NO_CLAIM_BANNER`, and all 4 `INV-002` flags
//!   unconditionally `false`);
//! - `public-m0`: runs `fmine-public` (registered issuer or explicit `--synthetic`), embeds every
//!   verified workbook anchor (SHA-256) and the `M0AS` assurance state-root certificate plus
//!   checked summary `Claim`s into `fmine-report::render_report`, and verifies the rendered bytes
//!   before emitting (`bd-072`);
//! - `verify`: independently checks any rendered Markdown report file against recorded SHA-256 and
//!   BLAKE3 digests plus `NO_CLAIM_BANNER` presence (`BD-124`, `FMINE-REF-505` on single-byte tamper).
//!
//! Determinism: BitwisePortable (canonical sorting, LF line endings, BLAKE3 + SHA-256 digests).

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

use fmine_claim::render::ClaimRenderInput;
use fmine_claim::{
    AdditivityClass, Claim, Confidentiality, Representation, SpatialSupport, UuTerm,
};
use fmine_core::anchor::SourceAnchor;
use fmine_core::hash::Digest32;
use fmine_evidence::{
    EpistemicStatus, EvidenceClass, KnowledgeState, KuKind, Refusal, RefusalCode,
};
use fmine_public::sources::load_issuer_profile;
use fmine_public::{
    Lane, PublicAssuranceReport, refuse_if_salted, run_public_assurance, run_synthetic_assurance,
};
use fmine_registry::toml_subset::{TomlDoc, TomlRow, TomlValue, parse_subset};
use fmine_report::{
    FD_FMD_00_FALLBACK_TAG, REPORT_FORMAT_VERSION, RenderedReport, ReportAnchorRef,
    ReportAuthorityFlags, ReportCertificateRef, ReportClaimEntry, ReportSection, ReportSpec,
    render_report, render_report_metadata_json, verify_rendered_report,
};

use crate::pilot::push_json_str;
use crate::reserves::parse_confidentiality_label;
use crate::review::ensure_not_in_protected_workspace_dir;

/// Schema identifier for `xtask render-report from-spec` TOML specifications (`BD-123`).
pub const REPORT_SPEC_SCHEMA: &str = "fmine.report-spec.v1";

/// Maximum admitted report spec or rendered Markdown file size (16 MiB).
pub const MAX_REPORT_FILE_BYTES: u64 = 16 * 1024 * 1024;

const USAGE: &str = concat!(
    "usage:\n",
    "  xtask render-report from-spec --spec <report.toml> [--out <report.md>] [--meta-out <meta.json>] [--json]\n",
    "  xtask render-report public-m0 (--issuer <issuer> [--through <YYYYQn>] | --synthetic) [--out <report.md>] [--meta-out <meta.json>] [--json]\n",
    "  xtask render-report verify --file <report.md> --sha256 <64hex> --blake3 <64hex> [--json]"
);

/// Parsed subcommand for `xtask render-report`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderReportCommand {
    FromSpec {
        spec: PathBuf,
        out: Option<PathBuf>,
        meta_out: Option<PathBuf>,
        json: bool,
    },
    PublicM0 {
        issuer: Option<String>,
        through: Option<String>,
        synthetic: bool,
        out: Option<PathBuf>,
        meta_out: Option<PathBuf>,
        json: bool,
    },
    Verify {
        file: PathBuf,
        sha256_hex: String,
        blake3_hex: String,
        json: bool,
    },
}

impl RenderReportCommand {
    #[must_use]
    pub const fn json(&self) -> bool {
        match self {
            Self::FromSpec { json, .. }
            | Self::PublicM0 { json, .. }
            | Self::Verify { json, .. } => *json,
        }
    }
}

/// Parses CLI arguments after `render-report`.
pub fn parse_render_report_args(args: &[String]) -> Result<RenderReportCommand, String> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err(USAGE.to_string());
    };
    let next_val = |idx: usize, name: &str| -> Result<String, String> {
        args.get(idx + 1)
            .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
            .cloned()
            .ok_or_else(|| format!("missing value for {name}\n{USAGE}"))
    };
    match sub {
        "from-spec" => {
            let mut spec: Option<PathBuf> = None;
            let mut out: Option<PathBuf> = None;
            let mut meta_out: Option<PathBuf> = None;
            let mut json = false;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--spec" => {
                        if spec
                            .replace(PathBuf::from(next_val(i, "--spec")?))
                            .is_some()
                        {
                            return Err(format!("duplicate --spec\n{USAGE}"));
                        }
                        i += 2;
                    }
                    "--out" => {
                        if out.replace(PathBuf::from(next_val(i, "--out")?)).is_some() {
                            return Err(format!("duplicate --out\n{USAGE}"));
                        }
                        i += 2;
                    }
                    "--meta-out" => {
                        if meta_out
                            .replace(PathBuf::from(next_val(i, "--meta-out")?))
                            .is_some()
                        {
                            return Err(format!("duplicate --meta-out\n{USAGE}"));
                        }
                        i += 2;
                    }
                    "--json" => {
                        if json {
                            return Err(format!("duplicate --json\n{USAGE}"));
                        }
                        json = true;
                        i += 1;
                    }
                    other => return Err(format!("unknown from-spec flag '{other}'\n{USAGE}")),
                }
            }
            Ok(RenderReportCommand::FromSpec {
                spec: spec.ok_or_else(|| format!("missing --spec\n{USAGE}"))?,
                out,
                meta_out,
                json,
            })
        }
        "public-m0" => {
            let mut issuer: Option<String> = None;
            let mut through: Option<String> = None;
            let mut synthetic = false;
            let mut out: Option<PathBuf> = None;
            let mut meta_out: Option<PathBuf> = None;
            let mut json = false;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--issuer" => {
                        if issuer.replace(next_val(i, "--issuer")?).is_some() {
                            return Err(format!("duplicate --issuer\n{USAGE}"));
                        }
                        i += 2;
                    }
                    "--through" => {
                        if through.replace(next_val(i, "--through")?).is_some() {
                            return Err(format!("duplicate --through\n{USAGE}"));
                        }
                        i += 2;
                    }
                    "--synthetic" => {
                        if synthetic {
                            return Err(format!("duplicate --synthetic\n{USAGE}"));
                        }
                        synthetic = true;
                        i += 1;
                    }
                    "--out" => {
                        if out.replace(PathBuf::from(next_val(i, "--out")?)).is_some() {
                            return Err(format!("duplicate --out\n{USAGE}"));
                        }
                        i += 2;
                    }
                    "--meta-out" => {
                        if meta_out
                            .replace(PathBuf::from(next_val(i, "--meta-out")?))
                            .is_some()
                        {
                            return Err(format!("duplicate --meta-out\n{USAGE}"));
                        }
                        i += 2;
                    }
                    "--json" => {
                        if json {
                            return Err(format!("duplicate --json\n{USAGE}"));
                        }
                        json = true;
                        i += 1;
                    }
                    other => return Err(format!("unknown public-m0 flag '{other}'\n{USAGE}")),
                }
            }
            if synthetic && (issuer.is_some() || through.is_some()) {
                return Err(format!(
                    "--synthetic cannot be combined with --issuer or --through\n{USAGE}"
                ));
            }
            if !synthetic && issuer.is_none() {
                return Err(format!(
                    "public-m0 requires either --issuer <issuer> or --synthetic\n{USAGE}"
                ));
            }
            Ok(RenderReportCommand::PublicM0 {
                issuer,
                through,
                synthetic,
                out,
                meta_out,
                json,
            })
        }
        "verify" => {
            let mut file: Option<PathBuf> = None;
            let mut sha256_hex: Option<String> = None;
            let mut blake3_hex: Option<String> = None;
            let mut json = false;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--file" => {
                        if file
                            .replace(PathBuf::from(next_val(i, "--file")?))
                            .is_some()
                        {
                            return Err(format!("duplicate --file\n{USAGE}"));
                        }
                        i += 2;
                    }
                    "--sha256" => {
                        if sha256_hex.replace(next_val(i, "--sha256")?).is_some() {
                            return Err(format!("duplicate --sha256\n{USAGE}"));
                        }
                        i += 2;
                    }
                    "--blake3" => {
                        if blake3_hex.replace(next_val(i, "--blake3")?).is_some() {
                            return Err(format!("duplicate --blake3\n{USAGE}"));
                        }
                        i += 2;
                    }
                    "--json" => {
                        if json {
                            return Err(format!("duplicate --json\n{USAGE}"));
                        }
                        json = true;
                        i += 1;
                    }
                    other => return Err(format!("unknown verify flag '{other}'\n{USAGE}")),
                }
            }
            Ok(RenderReportCommand::Verify {
                file: file.ok_or_else(|| format!("missing --file\n{USAGE}"))?,
                sha256_hex: sha256_hex.ok_or_else(|| format!("missing --sha256\n{USAGE}"))?,
                blake3_hex: blake3_hex.ok_or_else(|| format!("missing --blake3\n{USAGE}"))?,
                json,
            })
        }
        other => Err(format!(
            "unknown render-report subcommand '{other}'\n{USAGE}"
        )),
    }
}

fn domain_err(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, detail)
}

fn read_utf8_bounded(path: &Path, label: &str) -> Result<String, Refusal> {
    let file = fs::File::open(path).map_err(|e| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("cannot open {label} at {}: {e}", path.display()),
        )
    })?;
    let meta = file.metadata().map_err(|e| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("cannot stat {label} at {}: {e}", path.display()),
        )
    })?;
    if !meta.is_file() {
        return Err(Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("{label} at {} is not a regular file", path.display()),
        ));
    }
    let mut buf = Vec::new();
    file.take(MAX_REPORT_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| {
            Refusal::new(
                RefusalCode::InputMissingOrUnreadable506,
                format!("cannot read {label} at {}: {e}", path.display()),
            )
        })?;
    if buf.len() as u64 > MAX_REPORT_FILE_BYTES {
        return Err(domain_err(format!(
            "{label} at {} exceeds {MAX_REPORT_FILE_BYTES} bytes",
            path.display()
        )));
    }
    String::from_utf8(buf).map_err(|e| {
        Refusal::new(
            RefusalCode::SourceCellUnusable208,
            format!("{label} at {} is not valid UTF-8: {e}", path.display()),
        )
    })
}

fn parse_hex32(hex: &str, ctx: &str) -> Result<Digest32, Refusal> {
    if hex.len() != 64 {
        return Err(domain_err(format!(
            "{ctx}: expected 64 lowercase hex characters"
        )));
    }
    let bytes = hex.as_bytes();
    let mut out = [0u8; 32];
    for (idx, slot) in out.iter_mut().enumerate() {
        let hi = match bytes[idx * 2] {
            b'0'..=b'9' => bytes[idx * 2] - b'0',
            b'a'..=b'f' => bytes[idx * 2] - b'a' + 10,
            _ => return Err(domain_err(format!("{ctx}: invalid lowercase hex"))),
        };
        let lo = match bytes[idx * 2 + 1] {
            b'0'..=b'9' => bytes[idx * 2 + 1] - b'0',
            b'a'..=b'f' => bytes[idx * 2 + 1] - b'a' + 10,
            _ => return Err(domain_err(format!("{ctx}: invalid lowercase hex"))),
        };
        *slot = (hi << 4) | lo;
    }
    Ok(Digest32(out))
}

fn check_allowed_top(doc: &TomlDoc, allowed: &[&str]) -> Result<(), Refusal> {
    for f in &doc.top {
        if !allowed.contains(&f.key.as_str()) {
            return Err(domain_err(format!(
                "report spec: line {}: unknown top-level key '{}'",
                f.line, f.key
            )));
        }
    }
    Ok(())
}

fn check_allowed_row(row: &TomlRow, allowed: &[&str]) -> Result<(), Refusal> {
    for f in &row.fields {
        if !allowed.contains(&f.key.as_str()) {
            return Err(domain_err(format!(
                "report spec: line {}: unknown key '{}' in [[{}]]",
                f.line, f.key, row.table
            )));
        }
    }
    Ok(())
}

fn req_top_str<'a>(doc: &'a TomlDoc, key: &str) -> Result<&'a str, Refusal> {
    let f = doc
        .top_get(key)
        .ok_or_else(|| domain_err(format!("report spec: missing required key '{key}'")))?;
    match &f.value {
        TomlValue::Str(s) => Ok(s.as_str()),
        TomlValue::Int(_) => Err(domain_err(format!(
            "report spec: line {}: '{key}' must be a quoted string",
            f.line
        ))),
    }
}

fn opt_top_str<'a>(doc: &'a TomlDoc, key: &str) -> Result<Option<&'a str>, Refusal> {
    let Some(f) = doc.top_get(key) else {
        return Ok(None);
    };
    match &f.value {
        TomlValue::Str(s) => Ok(Some(s.as_str())),
        TomlValue::Int(_) => Err(domain_err(format!(
            "report spec: line {}: '{key}' must be a quoted string",
            f.line
        ))),
    }
}

fn req_row_str<'a>(row: &'a TomlRow, key: &str) -> Result<&'a str, Refusal> {
    let f = row.get(key).ok_or_else(|| {
        domain_err(format!(
            "report spec: line {}: [[{}]] missing required key '{key}'",
            row.line, row.table
        ))
    })?;
    match &f.value {
        TomlValue::Str(s) => Ok(s.as_str()),
        TomlValue::Int(_) => Err(domain_err(format!(
            "report spec: line {}: '{key}' must be a quoted string",
            f.line
        ))),
    }
}

fn opt_row_str<'a>(row: &'a TomlRow, key: &str) -> Result<Option<&'a str>, Refusal> {
    let Some(f) = row.get(key) else {
        return Ok(None);
    };
    match &f.value {
        TomlValue::Str(s) => Ok(Some(s.as_str())),
        TomlValue::Int(_) => Err(domain_err(format!(
            "report spec: line {}: '{key}' must be a quoted string",
            f.line
        ))),
    }
}

fn parse_evidence_class(raw: &str, line: usize) -> Result<EvidenceClass, Refusal> {
    match raw {
        "measured" => Ok(EvidenceClass::Measured),
        "derived" => Ok(EvidenceClass::Derived),
        "modelled_calibrated" => Ok(EvidenceClass::ModelledCalibrated),
        "modelled_uncalibrated" => Ok(EvidenceClass::ModelledUncalibrated),
        "elicited" => Ok(EvidenceClass::Elicited),
        "assumed" => Ok(EvidenceClass::Assumed),
        "issuer" => Ok(EvidenceClass::ISSUER),
        other => Err(domain_err(format!(
            "report spec: line {line}: unknown evidence_class '{other}'"
        ))),
    }
}

fn parse_epistemic_status(raw: &str, line: usize) -> Result<EpistemicStatus, Refusal> {
    match raw {
        "known_known" => Ok(EpistemicStatus::KnownKnown),
        "ku_aleatory" => Ok(EpistemicStatus::KnownUnknown(KuKind::Aleatory)),
        "ku_parametric" => Ok(EpistemicStatus::KnownUnknown(KuKind::Parametric)),
        "unmodelled_budget" => Ok(EpistemicStatus::UnmodelledBudget),
        other => Err(domain_err(format!(
            "report spec: line {line}: unknown epistemic_status '{other}'"
        ))),
    }
}

fn parse_knowledge_state(raw: &str, line: usize) -> Result<KnowledgeState, Refusal> {
    match raw {
        "known" => Ok(KnowledgeState::Known),
        "estimated" => Ok(KnowledgeState::Estimated),
        "unknown" => Ok(KnowledgeState::Unknown),
        "conflicted" => Ok(KnowledgeState::Conflicted),
        "stale" => Ok(KnowledgeState::Stale),
        "not_observable" => Ok(KnowledgeState::NotObservable),
        "redacted" => Ok(KnowledgeState::Redacted),
        "indeterminate" => Ok(KnowledgeState::Indeterminate),
        "not_applicable" => Ok(KnowledgeState::NotApplicable),
        other => Err(domain_err(format!(
            "report spec: line {line}: unknown knowledge_state '{other}'"
        ))),
    }
}

/// Parses a strict `fmine.report-spec.v1` TOML specification into a [`ReportSpec`].
pub fn parse_report_spec_toml(text: &str) -> Result<ReportSpec, Refusal> {
    let doc = parse_subset(text).map_err(|e| domain_err(format!("report spec TOML error: {e}")))?;
    check_allowed_top(
        &doc,
        &[
            "schema",
            "title",
            "subtitle",
            "lane_label",
            "issuer_disclaimer",
            "reader_clearance",
        ],
    )?;
    let schema = req_top_str(&doc, "schema")?;
    if schema != REPORT_SPEC_SCHEMA {
        return Err(domain_err(format!(
            "report spec schema '{schema}' != '{REPORT_SPEC_SCHEMA}'"
        )));
    }
    let title = req_top_str(&doc, "title")?.to_string();
    let subtitle = opt_top_str(&doc, "subtitle")?.map(str::to_string);
    let lane_label = req_top_str(&doc, "lane_label")?.to_string();
    let issuer_disclaimer = opt_top_str(&doc, "issuer_disclaimer")?.map(str::to_string);
    let reader_clearance =
        parse_confidentiality_label(req_top_str(&doc, "reader_clearance")?, "reader_clearance")?;

    for row in &doc.rows {
        if !matches!(
            row.table.as_str(),
            "anchor" | "certificate" | "section" | "claim" | "note"
        ) {
            return Err(domain_err(format!(
                "report spec: line {}: unknown table [[{}]]",
                row.line, row.table
            )));
        }
    }

    let mut anchors = Vec::new();
    for row in doc.rows_of("anchor") {
        check_allowed_row(row, &["label", "anchor_id", "sha256_hex", "locator"])?;
        anchors.push(ReportAnchorRef {
            label: req_row_str(row, "label")?.to_string(),
            anchor_id: req_row_str(row, "anchor_id")?.to_string(),
            sha256_hex: req_row_str(row, "sha256_hex")?.to_string(),
            locator: req_row_str(row, "locator")?.to_string(),
        });
    }

    let mut certificates = Vec::new();
    for row in doc.rows_of("certificate") {
        check_allowed_row(
            row,
            &["label", "cert_id", "digest_hex", "determinism_class"],
        )?;
        certificates.push(ReportCertificateRef {
            label: req_row_str(row, "label")?.to_string(),
            cert_id: req_row_str(row, "cert_id")?.to_string(),
            digest_hex: req_row_str(row, "digest_hex")?.to_string(),
            determinism_class: req_row_str(row, "determinism_class")?.to_string(),
        });
    }

    let mut claims_by_section: BTreeMap<String, Vec<ReportClaimEntry>> = BTreeMap::new();
    for row in doc.rows_of("claim") {
        check_allowed_row(
            row,
            &[
                "section_id",
                "metric_key",
                "value_text",
                "unit",
                "evidence_class",
                "epistemic_status",
                "knowledge_state",
                "confidentiality",
                "anchor_path",
                "anchor_sha256",
                "anchor_locator",
                "calibration_summary",
                "uu_scenario_id",
                "uu_description",
                "uu_trigger",
                "uu_downside_usd_m",
            ],
        )?;
        let sec_id = req_row_str(row, "section_id")?.to_string();
        let metric_key = req_row_str(row, "metric_key")?;
        let value_text = req_row_str(row, "value_text")?;
        let unit = req_row_str(row, "unit")?;
        let ev_class = parse_evidence_class(req_row_str(row, "evidence_class")?, row.line)?;
        let ep_status = parse_epistemic_status(req_row_str(row, "epistemic_status")?, row.line)?;
        let k_state = parse_knowledge_state(req_row_str(row, "knowledge_state")?, row.line)?;
        let conf = parse_confidentiality_label(
            req_row_str(row, "confidentiality")?,
            "claim.confidentiality",
        )?;
        let anchor_sha = parse_hex32(req_row_str(row, "anchor_sha256")?, "claim.anchor_sha256")?;
        let anchor = SourceAnchor::new(
            req_row_str(row, "anchor_path")?,
            anchor_sha.0,
            req_row_str(row, "anchor_locator")?,
        );
        let uu_terms = match (
            opt_row_str(row, "uu_scenario_id")?,
            opt_row_str(row, "uu_description")?,
            opt_row_str(row, "uu_trigger")?,
            opt_row_str(row, "uu_downside_usd_m")?,
        ) {
            (None, None, None, None) => Vec::new(),
            (Some(sid), Some(desc), Some(trig), Some(down)) => {
                let exposure = down
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .ok_or_else(|| {
                        domain_err(format!(
                            "report spec: line {}: invalid uu_downside_usd_m '{down}'",
                            row.line
                        ))
                    })?;
                vec![UuTerm {
                    scenario_id: sid.to_string(),
                    description: desc.to_string(),
                    downside_exposure_usd_m: exposure,
                    trigger_indicator: trig.to_string(),
                }]
            }
            _ => {
                return Err(domain_err(format!(
                    "report spec: line {}: uu_scenario_id, uu_description, uu_trigger, and uu_downside_usd_m must all be provided together",
                    row.line
                )));
            }
        };

        let claim = Claim::new(
            metric_key,
            value_text.to_string(),
            value_text,
            Representation::Deterministic,
            SpatialSupport::PeriodAggregate,
            AdditivityClass::NonAdditive,
            ev_class,
            ep_status,
            k_state,
            conf,
            uu_terms,
            Vec::new(),
            vec![anchor],
        );
        let cal_summary = opt_row_str(row, "calibration_summary")?;
        let entry = ReportClaimEntry::from_claim(
            &ClaimRenderInput {
                claim: &claim,
                value_range_text: value_text,
                unit,
                calibration_summary: cal_summary,
                flip_margin: None,
            },
            &reader_clearance,
        )?;
        claims_by_section.entry(sec_id).or_default().push(entry);
    }

    let mut notes_by_section: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for row in doc.rows_of("note") {
        check_allowed_row(row, &["section_id", "text"])?;
        let sec_id = req_row_str(row, "section_id")?.to_string();
        let note_text = req_row_str(row, "text")?.to_string();
        notes_by_section.entry(sec_id).or_default().push(note_text);
    }

    let mut sections = Vec::new();
    let mut seen_sections = std::collections::BTreeSet::new();
    for row in doc.rows_of("section") {
        check_allowed_row(row, &["section_id", "heading", "summary"])?;
        let sec_id = req_row_str(row, "section_id")?.to_string();
        if !seen_sections.insert(sec_id.clone()) {
            return Err(domain_err(format!(
                "report spec: line {}: duplicate section_id '{sec_id}'",
                row.line
            )));
        }
        sections.push(ReportSection {
            heading: req_row_str(row, "heading")?.to_string(),
            summary: opt_row_str(row, "summary")?.unwrap_or("").to_string(),
            entries: claims_by_section.remove(&sec_id).unwrap_or_default(),
            notes: notes_by_section.remove(&sec_id).unwrap_or_default(),
        });
    }
    if let Some(orphan) = claims_by_section.keys().next() {
        return Err(domain_err(format!(
            "report spec: [[claim]] references unknown section_id '{orphan}'"
        )));
    }
    if let Some(orphan) = notes_by_section.keys().next() {
        return Err(domain_err(format!(
            "report spec: [[note]] references unknown section_id '{orphan}'"
        )));
    }

    Ok(ReportSpec {
        title,
        subtitle,
        lane_label,
        issuer_disclaimer,
        reader_clearance,
        anchors,
        certificates,
        sections,
    })
}

/// Converts a [`PublicAssuranceReport`] (`fmine-public`) into a verified [`ReportSpec`] for
/// `fmine-report` (`bd-072` M0 report with anchors, certificates, and `no_claim` line).
pub fn build_m0_report_spec(report: &PublicAssuranceReport) -> Result<ReportSpec, Refusal> {
    let public = Confidentiality::public();
    let mut anchors: Vec<ReportAnchorRef> = Vec::with_capacity(report.sources.len().max(1));
    let mut primary_source_anchor: Option<SourceAnchor> = None;

    for (idx, src) in report.sources.iter().enumerate() {
        let sha = Digest32(src.workbook.sha256);
        let sha_hex = sha.to_hex();
        let locator = format!(
            "{}:{} ({} numeric cells, {} visible sheets)",
            src.quarter,
            src.kind.as_str(),
            src.census.numeric_cells,
            src.census.visible_sheets
        );
        if primary_source_anchor.is_none() {
            primary_source_anchor = Some(SourceAnchor::new(&src.file_name, sha.0, &locator));
        }
        anchors.push(ReportAnchorRef {
            label: src.file_name.clone(),
            anchor_id: format!("anc_{}_{:02}", src.quarter, idx + 1),
            sha256_hex: sha_hex,
            locator,
        });
    }
    let fallback_anchor = primary_source_anchor.unwrap_or_else(|| {
        SourceAnchor::new(
            format!("m0:{}:state_root", report.issuer),
            report.ledger_anchor.state_root.0,
            report.ledger_anchor.anchor_id().to_string(),
        )
    });
    if anchors.is_empty() {
        anchors.push(ReportAnchorRef {
            label: format!("m0-{}", report.issuer),
            anchor_id: report.ledger_anchor.anchor_id().to_string(),
            sha256_hex: report.ledger_anchor.state_root.to_hex(),
            locator: format!("lane:{}", report.lane.as_str()),
        });
    }

    let certificates = vec![ReportCertificateRef {
        label: "m0-public-assurance".to_string(),
        cert_id: report.ledger_anchor.anchor_id().to_string(),
        digest_hex: report.ledger_anchor.state_root.to_hex(),
        determinism_class: "Exact".to_string(),
    }];

    let mk_entry = |key: &str,
                    count: usize,
                    unit: &str,
                    state: KnowledgeState|
     -> Result<ReportClaimEntry, Refusal> {
        let val = count.to_string();
        let claim = Claim::new(
            key,
            val.clone(),
            &val,
            Representation::Deterministic,
            SpatialSupport::PeriodAggregate,
            AdditivityClass::ExtensiveAdditive,
            EvidenceClass::Derived,
            EpistemicStatus::KnownKnown,
            state,
            public.clone(),
            Vec::new(),
            Vec::new(),
            vec![fallback_anchor.clone()],
        );
        ReportClaimEntry::from_claim(
            &ClaimRenderInput {
                claim: &claim,
                value_range_text: &val,
                unit,
                calibration_summary: None,
                flip_margin: None,
            },
            &public,
        )
    };

    let n_total = report.instances.len();
    let n_i = report.count_state("i");
    let n_ii = report.count_state("ii");
    let n_iii = report.count_state("iii");
    let n_iv = report.count_state("iv");
    let n_v = report.count_state("v");
    let n_np = report.count_state("np");

    let entries = vec![
        mk_entry(
            &format!("{}.m0.aisc_instances_total", report.issuer),
            n_total,
            "identity instances",
            KnowledgeState::Known,
        )?,
        mk_entry(
            &format!("{}.m0.aisc_state_i_consistent", report.issuer),
            n_i,
            "state (i) consistent",
            KnowledgeState::Known,
        )?,
        mk_entry(
            &format!("{}.m0.aisc_state_ii_explained", report.issuer),
            n_ii,
            "state (ii) explained",
            KnowledgeState::Known,
        )?,
        mk_entry(
            &format!("{}.m0.aisc_state_iii_discrepancy", report.issuer),
            n_iii,
            "state (iii) issuer discrepancies",
            if n_iii > 0 {
                KnowledgeState::Conflicted
            } else {
                KnowledgeState::Known
            },
        )?,
        mk_entry(
            &format!("{}.m0.aisc_state_iv_undecidable", report.issuer),
            n_iv,
            "state (iv) undecidable",
            if n_iv > 0 {
                KnowledgeState::Indeterminate
            } else {
                KnowledgeState::Known
            },
        )?,
        mk_entry(
            &format!("{}.m0.aisc_state_v_refused", report.issuer),
            n_v,
            "state (v) refused",
            KnowledgeState::Known,
        )?,
        mk_entry(
            &format!("{}.m0.aisc_not_published", report.issuer),
            n_np,
            "not-published (np)",
            KnowledgeState::Known,
        )?,
    ];

    let (lane_label, disclaimer) = match report.lane {
        Lane::Public => (
            "public".to_string(),
            "Built strictly from registered public filings; no affiliation with any issuer is implied."
                .to_string(),
        ),
        Lane::Synthetic => (
            "synthetic".to_string(),
            "Synthetic public-lane verification run; not real issuer data; not gate-eligible; no affiliation implied."
                .to_string(),
        ),
    };

    let subtitle = match &report.through {
        Some(bound) => format!(
            "Issuer '{}' through {} | Anchor {} | Gate-eligible: {}",
            report.issuer,
            bound,
            report.ledger_anchor.anchor_id(),
            report.gate_eligible()
        ),
        None => format!(
            "Issuer '{}' | Anchor {} | Gate-eligible: {}",
            report.issuer,
            report.ledger_anchor.anchor_id(),
            report.gate_eligible()
        ),
    };

    let notes = vec![
        format!("Verified sources: {} workbooks", report.sources.len()),
        format!(
            "Visible AISC tables: {}; relaxation-only checks: {}",
            report.aisc_tables,
            report.relaxation_only()
        ),
        format!(
            "Mine Stats ledger instances: {}; infeasible joint components: {}",
            report.mine_ledger.instances.len(),
            report.mine_ledger.infeasible.len()
        ),
    ];

    Ok(ReportSpec {
        title: format!("M0 Public-Lane Assurance Report ({})", report.issuer),
        subtitle: Some(subtitle),
        lane_label,
        issuer_disclaimer: Some(disclaimer),
        reader_clearance: public,
        anchors,
        certificates,
        sections: vec![ReportSection {
            heading: "Five-State Identity Ledger Summary".to_string(),
            summary: "Exact counts over visible AISC identity instances bound to verified source workbooks; consistency never proves an issuer assertion true.".to_string(),
            entries,
            notes,
        }],
    })
}

fn lexical_norm(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                let _ = out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn write_optional_outputs(
    workspace_root: &Path,
    out: Option<&Path>,
    meta_out: Option<&Path>,
    rendered: &RenderedReport,
    meta_json: &str,
) -> Result<(), Refusal> {
    let md_path = out.map(|p| workspace_root.join(p));
    let meta_path = meta_out.map(|p| workspace_root.join(p));

    if let (Some(a), Some(b)) = (&md_path, &meta_path)
        && lexical_norm(a) == lexical_norm(b)
    {
        return Err(domain_err(
            "--out and --meta-out must point to distinct files",
        ));
    }
    if let Some(p) = &md_path {
        ensure_not_in_protected_workspace_dir(p, "report output path")?;
        if p.symlink_metadata().is_ok() {
            return Err(Refusal::new(
                RefusalCode::FrozenRecordMutation507,
                format!(
                    "report output already exists at {}; refusing overwrite",
                    p.display()
                ),
            ));
        }
    }
    if let Some(p) = &meta_path {
        ensure_not_in_protected_workspace_dir(p, "report metadata output path")?;
        if p.symlink_metadata().is_ok() {
            return Err(Refusal::new(
                RefusalCode::FrozenRecordMutation507,
                format!(
                    "report metadata output already exists at {}; refusing overwrite",
                    p.display()
                ),
            ));
        }
    }

    let write_new = |path: &Path, bytes: &[u8], label: &str| -> Result<(), Refusal> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|e| {
                Refusal::new(
                    RefusalCode::InputMissingOrUnreadable506,
                    format!(
                        "cannot create parent dir for {label} {}: {e}",
                        path.display()
                    ),
                )
            })?;
        }
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| {
                Refusal::new(
                    RefusalCode::FrozenRecordMutation507,
                    format!("cannot create {label} at {}: {e}", path.display()),
                )
            })?;
        f.write_all(bytes).map_err(|e| {
            Refusal::new(
                RefusalCode::InputMissingOrUnreadable506,
                format!("failed writing {label} at {}: {e}", path.display()),
            )
        })
    };

    if let Some(p) = &md_path {
        write_new(p, rendered.markdown.as_bytes(), "report Markdown")?;
    }
    if let Some(p) = &meta_path {
        let mut line = meta_json.to_string();
        line.push('\n');
        write_new(p, line.as_bytes(), "report metadata JSON")?;
    }
    Ok(())
}

/// Executes a parsed `xtask render-report` subcommand (`BD-123`, `BD-124`, `bd-072`).
pub fn run_render_report(
    workspace_root: &Path,
    cmd: &RenderReportCommand,
) -> Result<String, Refusal> {
    match cmd {
        RenderReportCommand::FromSpec {
            spec,
            out,
            meta_out,
            json,
        } => {
            let text = read_utf8_bounded(&workspace_root.join(spec), "report spec")?;
            let parsed = parse_report_spec_toml(&text)?;
            let rendered = render_report(&parsed)?;
            verify_rendered_report(&rendered)?;
            let meta_json = render_report_metadata_json(&rendered);
            write_optional_outputs(
                workspace_root,
                out.as_deref(),
                meta_out.as_deref(),
                &rendered,
                &meta_json,
            )?;
            if *json {
                Ok(meta_json)
            } else {
                Ok(rendered.markdown)
            }
        }
        RenderReportCommand::PublicM0 {
            issuer,
            through,
            synthetic,
            out,
            meta_out,
            json,
        } => {
            let assurance = if *synthetic {
                run_synthetic_assurance(&[])?
            } else {
                refuse_if_salted(workspace_root)?;
                let issuer_name = issuer
                    .as_deref()
                    .ok_or_else(|| domain_err("public-m0 requires --issuer or --synthetic"))?;
                let profile = load_issuer_profile(workspace_root, issuer_name)?;
                let profile = match through.as_deref() {
                    Some(bound) => profile.through(bound)?,
                    None => profile,
                };
                run_public_assurance(&profile, workspace_root)?
            };
            let spec = build_m0_report_spec(&assurance)?;
            let rendered = render_report(&spec)?;
            verify_rendered_report(&rendered)?;
            let meta_json = render_report_metadata_json(&rendered);
            write_optional_outputs(
                workspace_root,
                out.as_deref(),
                meta_out.as_deref(),
                &rendered,
                &meta_json,
            )?;
            if *json {
                Ok(meta_json)
            } else {
                Ok(rendered.markdown)
            }
        }
        RenderReportCommand::Verify {
            file,
            sha256_hex,
            blake3_hex,
            json,
        } => {
            let md = read_utf8_bounded(&workspace_root.join(file), "rendered report Markdown")?;
            let expected_sha256 = parse_hex32(sha256_hex, "sha256")?;
            let expected_blake3 = parse_hex32(blake3_hex, "blake3")?;
            let candidate = RenderedReport {
                format_version: REPORT_FORMAT_VERSION,
                renderer_tag: FD_FMD_00_FALLBACK_TAG,
                markdown: md,
                canonical_inputs_digest: Digest32([0u8; 32]),
                markdown_sha256: expected_sha256,
                markdown_blake3: expected_blake3,
                authority_flags: ReportAuthorityFlags::new(),
                claim_count: 0,
                suppressed_claim_count: 0,
                anchor_count: 0,
                certificate_count: 0,
            };
            verify_rendered_report(&candidate)?;
            if *json {
                let mut out = String::from(
                    "{\"command\":\"render-report verify\",\"verified\":true,\"reserve_disclosure_claim\":false,\"execution_authorized\":false,\"geotechnical_signoff\":false,\"regulatory_compliance_claim\":false,\"markdown_sha256\":",
                );
                push_json_str(&mut out, &expected_sha256.to_hex());
                out.push_str(",\"markdown_blake3\":");
                push_json_str(&mut out, &expected_blake3.to_hex());
                out.push('}');
                Ok(out)
            } else {
                Ok(format!(
                    "render-report verify: PASS sha256={} blake3={}",
                    expected_sha256.to_hex(),
                    expected_blake3.to_hex()
                ))
            }
        }
    }
}
