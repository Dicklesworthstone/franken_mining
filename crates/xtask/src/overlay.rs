//! CLI & file-based loader for `bd-ou9p` private site overlay manifests, approval registers,
//! residency checks, and fail-closed reviewed-patch taint screening (`xtask check-overlay-patch`).
//!
//! Determinism: BitwisePortable

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use fmine_authz::AuthzError;
use fmine_authz::overlay::{
    ApprovalRegister, OVERLAY_MANIFEST_SCHEMA, OverlayConstant, PatchApprovalRecord,
    PatchAuditReport, PatchSubmission, PublicCoreHandoff, SiteOverlayManifest,
    prepare_public_handoff, validate_overlay_manifest, validate_overlay_residency,
};
use fmine_authz::residency::{DataClass, ResidencyRegistry};
use fmine_core::hash::Digest32;
use fmine_registry::toml_subset::{TomlDoc, TomlRow, TomlValue, parse_subset};

/// Schema identifier for private overlay approval-register TOML files (`bd-ou9p`).
pub const APPROVAL_REGISTER_SCHEMA: &str = "fmine.overlay-approvals.v1";

/// Maximum size accepted for manifest, approval register, or unified-diff inputs (16 MiB).
pub const MAX_OVERLAY_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Typed error from loading, validating, or residency-checking an overlay submission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayGateError {
    pub code: &'static str,
    pub detail: String,
}

impl OverlayGateError {
    fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
        }
    }

    fn from_authz(err: AuthzError) -> Self {
        let r = err.to_refusal();
        Self {
            code: r.code,
            detail: r.what,
        }
    }

    /// Renders a valid RFC 8259 single-line JSON error record.
    #[must_use]
    pub fn to_json_line(&self) -> String {
        let mut out = String::from("{\"approved\":false,\"code\":\"");
        out.push_str(self.code);
        out.push_str("\",\"detail\":\"");
        for ch in self.detail.chars() {
            match ch {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if (c as u32) < 0x20 => {
                    use std::fmt::Write as _;
                    let _ = write!(out, "\\u{:04x}", c as u32);
                }
                c => out.push(c),
            }
        }
        out.push_str("\"}");
        out
    }
}

impl fmt::Display for OverlayGateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.code, self.detail)
    }
}

/// CLI arguments for `xtask check-overlay-patch`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckOverlayArgs {
    pub manifest: PathBuf,
    pub approvals: PathBuf,
    pub patch: PathBuf,
    pub approval_id: Option<String>,
    pub host_country: Option<String>,
    pub data_class: DataClass,
    pub instruments: BTreeSet<String>,
    pub json: bool,
}

/// Outcome of running the file-based reviewed-patch gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverlayCheckOutcome {
    /// Clean patch with valid active approval and passing residency check (if requested).
    Approved(PublicCoreHandoff),
    /// Patch or approval rejected by the taint scanner / approval register (contains all findings).
    Rejected(PatchAuditReport),
}

fn read_bounded(path: &Path, label: &str) -> Result<Vec<u8>, OverlayGateError> {
    let file = fs::File::open(path).map_err(|e| {
        OverlayGateError::new(
            "FMINE-REF-506",
            format!("cannot read {label} at {}: {e}", path.display()),
        )
    })?;
    let meta = file.metadata().map_err(|e| {
        OverlayGateError::new(
            "FMINE-REF-506",
            format!("cannot stat {label} at {}: {e}", path.display()),
        )
    })?;
    if !meta.is_file() {
        return Err(OverlayGateError::new(
            "FMINE-REF-506",
            format!("{label} at {} is not a regular file", path.display()),
        ));
    }
    let mut buf = Vec::new();
    file.take(MAX_OVERLAY_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| {
            OverlayGateError::new(
                "FMINE-REF-506",
                format!("failed to read {label} at {}: {e}", path.display()),
            )
        })?;
    if buf.len() as u64 > MAX_OVERLAY_FILE_BYTES {
        return Err(OverlayGateError::new(
            "FMINE-REF-109",
            format!(
                "{label} at {} exceeds limit {MAX_OVERLAY_FILE_BYTES} bytes",
                path.display(),
            ),
        ));
    }
    Ok(buf)
}

fn read_utf8_bounded(path: &Path, label: &str) -> Result<String, OverlayGateError> {
    let bytes = read_bounded(path, label)?;
    String::from_utf8(bytes).map_err(|e| {
        OverlayGateError::new(
            "FMINE-REF-208",
            format!("{label} at {} is not valid UTF-8: {e}", path.display()),
        )
    })
}

fn domain_err(detail: impl Into<String>) -> OverlayGateError {
    OverlayGateError::new("FMINE-REF-109", detail)
}

fn req_top_str<'a>(doc: &'a TomlDoc, key: &str, label: &str) -> Result<&'a str, OverlayGateError> {
    let field = doc
        .top_get(key)
        .ok_or_else(|| domain_err(format!("{label}: missing required top-level key '{key}'")))?;
    match &field.value {
        TomlValue::Str(s) => Ok(s.as_str()),
        TomlValue::Int(_) => Err(domain_err(format!(
            "{label}: line {}: '{key}' must be a quoted string",
            field.line
        ))),
    }
}

fn req_row_str<'a>(row: &'a TomlRow, key: &str, label: &str) -> Result<&'a str, OverlayGateError> {
    let field = row.get(key).ok_or_else(|| {
        domain_err(format!(
            "{label}: line {} [[{}]] missing required key '{key}'",
            row.line, row.table
        ))
    })?;
    match &field.value {
        TomlValue::Str(s) => Ok(s.as_str()),
        TomlValue::Int(_) => Err(domain_err(format!(
            "{label}: line {}: '{key}' must be a quoted string",
            field.line
        ))),
    }
}

fn opt_row_str<'a>(
    row: &'a TomlRow,
    key: &str,
    label: &str,
) -> Result<Option<&'a str>, OverlayGateError> {
    let Some(field) = row.get(key) else {
        return Ok(None);
    };
    match &field.value {
        TomlValue::Str(s) => Ok(Some(s.as_str())),
        TomlValue::Int(_) => Err(domain_err(format!(
            "{label}: line {}: '{key}' must be a quoted string",
            field.line
        ))),
    }
}

fn check_allowed_top(doc: &TomlDoc, allowed: &[&str], label: &str) -> Result<(), OverlayGateError> {
    for field in &doc.top {
        if !allowed.contains(&field.key.as_str()) {
            return Err(domain_err(format!(
                "{label}: line {}: unknown top-level key '{}'",
                field.line, field.key
            )));
        }
    }
    Ok(())
}

fn check_allowed_row(row: &TomlRow, allowed: &[&str], label: &str) -> Result<(), OverlayGateError> {
    for field in &row.fields {
        if !allowed.contains(&field.key.as_str()) {
            return Err(domain_err(format!(
                "{label}: line {}: unknown key '{}' in [[{}]]",
                field.line, field.key, row.table
            )));
        }
    }
    Ok(())
}

fn parse_digest32(hex: &str, label: &str, line: usize) -> Result<Digest32, OverlayGateError> {
    if hex.len() != 64 {
        return Err(domain_err(format!(
            "{label}: line {line}: patch_digest must be 64 lowercase hex characters"
        )));
    }
    let bytes = hex.as_bytes();
    let mut out = [0u8; 32];
    for (idx, slot) in out.iter_mut().enumerate() {
        let hi = hex_nibble(bytes[idx * 2]).ok_or_else(|| {
            domain_err(format!(
                "{label}: line {line}: patch_digest contains invalid lowercase hex"
            ))
        })?;
        let lo = hex_nibble(bytes[idx * 2 + 1]).ok_or_else(|| {
            domain_err(format!(
                "{label}: line {line}: patch_digest contains invalid lowercase hex"
            ))
        })?;
        *slot = (hi << 4) | lo;
    }
    Ok(Digest32(out))
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    }
}

/// Parses and validates a strict `fmine.site-overlay.v1` TOML manifest (`bd-ou9p`).
pub fn parse_overlay_manifest_toml(text: &str) -> Result<SiteOverlayManifest, OverlayGateError> {
    let doc =
        parse_subset(text).map_err(|e| domain_err(format!("overlay manifest TOML error: {e}")))?;
    check_allowed_top(
        &doc,
        &[
            "schema",
            "overlay_id",
            "site_id",
            "origin_country",
            "pinned_core_revision",
        ],
        "overlay manifest",
    )?;
    let schema = req_top_str(&doc, "schema", "overlay manifest")?.to_string();
    if schema != OVERLAY_MANIFEST_SCHEMA {
        return Err(domain_err(format!(
            "overlay manifest schema '{schema}' != '{OVERLAY_MANIFEST_SCHEMA}'"
        )));
    }
    let overlay_id = req_top_str(&doc, "overlay_id", "overlay manifest")?.to_string();
    let site_id = req_top_str(&doc, "site_id", "overlay manifest")?.to_string();
    let origin_country = req_top_str(&doc, "origin_country", "overlay manifest")?.to_string();
    let pinned_core_revision =
        req_top_str(&doc, "pinned_core_revision", "overlay manifest")?.to_string();

    let mut registry_files = BTreeSet::new();
    let mut fitted_constants = Vec::new();
    let mut deny_identifiers = BTreeSet::new();
    let mut allowed_reviewers = BTreeSet::new();

    for row in &doc.rows {
        match row.table.as_str() {
            "registry_file" => {
                check_allowed_row(row, &["path"], "overlay manifest")?;
                let p = req_row_str(row, "path", "overlay manifest")?.to_string();
                if !registry_files.insert(p) {
                    return Err(domain_err(format!(
                        "overlay manifest: line {}: duplicate [[registry_file]] path",
                        row.line
                    )));
                }
            }
            "fitted_constant" => {
                check_allowed_row(row, &["name", "raw_value", "unit"], "overlay manifest")?;
                fitted_constants.push(OverlayConstant {
                    name: req_row_str(row, "name", "overlay manifest")?.to_string(),
                    raw_value: req_row_str(row, "raw_value", "overlay manifest")?.to_string(),
                    unit: opt_row_str(row, "unit", "overlay manifest")?.map(str::to_string),
                });
            }
            "deny_identifier" => {
                check_allowed_row(row, &["value"], "overlay manifest")?;
                let v = req_row_str(row, "value", "overlay manifest")?.to_string();
                if !deny_identifiers.insert(v) {
                    return Err(domain_err(format!(
                        "overlay manifest: line {}: duplicate [[deny_identifier]] value",
                        row.line
                    )));
                }
            }
            "reviewer" => {
                check_allowed_row(row, &["id"], "overlay manifest")?;
                let id = req_row_str(row, "id", "overlay manifest")?.to_string();
                if !allowed_reviewers.insert(id) {
                    return Err(domain_err(format!(
                        "overlay manifest: line {}: duplicate [[reviewer]] id",
                        row.line
                    )));
                }
            }
            other => {
                return Err(domain_err(format!(
                    "overlay manifest: line {}: unknown table [[{other}]]",
                    row.line
                )));
            }
        }
    }

    let manifest = SiteOverlayManifest {
        schema,
        overlay_id,
        site_id,
        origin_country,
        pinned_core_revision,
        registry_files,
        fitted_constants,
        deny_identifiers,
        allowed_reviewers,
    };
    validate_overlay_manifest(&manifest).map_err(OverlayGateError::from_authz)?;
    Ok(manifest)
}

/// Parses and validates a strict `fmine.overlay-approvals.v1` TOML register (`bd-ou9p`).
pub fn parse_approval_register_toml(text: &str) -> Result<ApprovalRegister, OverlayGateError> {
    let doc =
        parse_subset(text).map_err(|e| domain_err(format!("approval register TOML error: {e}")))?;
    check_allowed_top(&doc, &["schema"], "approval register")?;
    let schema = req_top_str(&doc, "schema", "approval register")?;
    if schema != APPROVAL_REGISTER_SCHEMA {
        return Err(domain_err(format!(
            "approval register schema '{schema}' != '{APPROVAL_REGISTER_SCHEMA}'"
        )));
    }

    let mut register = ApprovalRegister::new();
    for row in &doc.rows {
        if row.table != "approval" {
            return Err(domain_err(format!(
                "approval register: line {}: unknown table [[{}]]",
                row.line, row.table
            )));
        }
        check_allowed_row(
            row,
            &[
                "approval_id",
                "reviewer_id",
                "overlay_id",
                "core_revision",
                "patch_digest",
                "approved_at_utc",
                "revoked",
            ],
            "approval register",
        )?;
        let revoked = match opt_row_str(row, "revoked", "approval register")? {
            None | Some("false") => false,
            Some("true") => true,
            Some(other) => {
                return Err(domain_err(format!(
                    "approval register: line {}: revoked must be \"true\" or \"false\", got '{other}'",
                    row.line
                )));
            }
        };
        let record = PatchApprovalRecord {
            approval_id: req_row_str(row, "approval_id", "approval register")?.to_string(),
            reviewer_id: req_row_str(row, "reviewer_id", "approval register")?.to_string(),
            overlay_id: req_row_str(row, "overlay_id", "approval register")?.to_string(),
            core_revision: req_row_str(row, "core_revision", "approval register")?.to_string(),
            patch_digest: parse_digest32(
                req_row_str(row, "patch_digest", "approval register")?,
                "approval register",
                row.line,
            )?,
            approved_at_utc: req_row_str(row, "approved_at_utc", "approval register")?.to_string(),
            revoked,
        };
        register
            .register(record)
            .map_err(OverlayGateError::from_authz)?;
    }
    Ok(register)
}

/// Parses CLI arguments after `xtask check-overlay-patch`.
pub fn parse_check_overlay_args(args: &[String]) -> Result<CheckOverlayArgs, String> {
    let usage = "usage: xtask check-overlay-patch --manifest <overlay.toml> --approvals <approvals.toml> --patch <patch.diff> [--approval-id <id>] [--host-country <CC>] [--data-class personal|production|geoscience|financial|state_secret|aggregate] [--instrument <id>]... [--json]";
    let mut manifest: Option<PathBuf> = None;
    let mut approvals: Option<PathBuf> = None;
    let mut patch: Option<PathBuf> = None;
    let mut approval_id: Option<String> = None;
    let mut host_country: Option<String> = None;
    let mut data_class: Option<DataClass> = None;
    let mut instruments = BTreeSet::new();
    let mut json = false;

    let mut i = 0usize;
    while i < args.len() {
        let flag = args[i].as_str();
        let next_val = |idx: &mut usize, name: &str| -> Result<String, String> {
            *idx += 1;
            let val = args
                .get(*idx)
                .filter(|v| !v.trim().is_empty() && !v.starts_with("--"))
                .ok_or_else(|| format!("missing value for {name}\n{usage}"))?;
            Ok(val.clone())
        };
        match flag {
            "--manifest" => {
                if manifest
                    .replace(PathBuf::from(next_val(&mut i, flag)?))
                    .is_some()
                {
                    return Err(format!("duplicate {flag}\n{usage}"));
                }
            }
            "--approvals" => {
                if approvals
                    .replace(PathBuf::from(next_val(&mut i, flag)?))
                    .is_some()
                {
                    return Err(format!("duplicate {flag}\n{usage}"));
                }
            }
            "--patch" => {
                if patch
                    .replace(PathBuf::from(next_val(&mut i, flag)?))
                    .is_some()
                {
                    return Err(format!("duplicate {flag}\n{usage}"));
                }
            }
            "--approval-id" => {
                if approval_id.replace(next_val(&mut i, flag)?).is_some() {
                    return Err(format!("duplicate {flag}\n{usage}"));
                }
            }
            "--host-country" => {
                if host_country.replace(next_val(&mut i, flag)?).is_some() {
                    return Err(format!("duplicate {flag}\n{usage}"));
                }
            }
            "--data-class" => {
                let raw = next_val(&mut i, flag)?;
                let parsed = DataClass::parse(&raw)
                    .ok_or_else(|| format!("unknown --data-class '{raw}'\n{usage}"))?;
                if data_class.replace(parsed).is_some() {
                    return Err(format!("duplicate {flag}\n{usage}"));
                }
            }
            "--instrument" => {
                instruments.insert(next_val(&mut i, flag)?);
            }
            "--json" => {
                if json {
                    return Err(format!("duplicate --json\n{usage}"));
                }
                json = true;
            }
            other => return Err(format!("unknown argument '{other}'\n{usage}")),
        }
        i += 1;
    }

    if host_country.is_none() && (data_class.is_some() || !instruments.is_empty()) {
        return Err(format!(
            "--data-class and --instrument require --host-country\n{usage}"
        ));
    }

    Ok(CheckOverlayArgs {
        manifest: manifest.ok_or_else(|| format!("missing --manifest\n{usage}"))?,
        approvals: approvals.ok_or_else(|| format!("missing --approvals\n{usage}"))?,
        patch: patch.ok_or_else(|| format!("missing --patch\n{usage}"))?,
        approval_id,
        host_country,
        data_class: data_class.unwrap_or(DataClass::Personal),
        instruments,
        json,
    })
}

/// Runs the full reviewed-patch gate against on-disk manifest, approval register, and patch files.
pub fn check_overlay_patch_files(
    workspace_root: &Path,
    args: &CheckOverlayArgs,
) -> Result<OverlayCheckOutcome, OverlayGateError> {
    let manifest_text =
        read_utf8_bounded(&workspace_root.join(&args.manifest), "overlay manifest")?;
    let approvals_text =
        read_utf8_bounded(&workspace_root.join(&args.approvals), "approval register")?;
    let patch_bytes = read_bounded(&workspace_root.join(&args.patch), "unified diff patch")?;

    let manifest = parse_overlay_manifest_toml(&manifest_text)?;
    let register = parse_approval_register_toml(&approvals_text)?;

    if let Some(host_country) = &args.host_country {
        let residency = ResidencyRegistry::load_from_root(workspace_root)
            .map_err(OverlayGateError::from_authz)?;
        let _ = validate_overlay_residency(
            &manifest,
            host_country,
            args.data_class,
            &args.instruments,
            &residency,
        )
        .map_err(OverlayGateError::from_authz)?;
    }

    let submission = PatchSubmission {
        patch_bytes: &patch_bytes,
        approval_id: args.approval_id.as_deref(),
    };
    match prepare_public_handoff(&manifest, &register, &submission)
        .map_err(OverlayGateError::from_authz)?
    {
        Ok(handoff) => Ok(OverlayCheckOutcome::Approved(handoff)),
        Err(report) => Ok(OverlayCheckOutcome::Rejected(report)),
    }
}
