//! Determinism: BitwisePortable
//!
//! Private site overlay manifests, residency checks, and fail-closed reviewed-patch taint screening
//! for patches crossing from an issuer's private overlay repository into the public core
//! (`bd-ou9p`, plan §31.1–§31.2, `INV-007`).
//!
//! DESIGN: Data before code — site registries, F-factor/pack definitions, residency overrides,
//! fitted card constants, and site-specific adapters live in a private overlay repository that pins
//! an exact public-core commit digest. A general fix may cross to the public repository ONLY as a
//! unified diff carrying:
//! 1. an active, unrevoked issuer reviewer `approval_id` bound to the exact SHA-256 `patch_digest`
//!    and `pinned_core_revision` in the private `ApprovalRegister`; and
//! 2. zero taint findings from the overlay-local scanner (overlay constants after exact decimal
//!    and rational unit-scale normalization, site/person deny-list identifiers, forbidden data
//!    files, and fixtures lacking an `fmine-gen` seed or cited public locator).
//!
//! NO-CLAIM: A literal scanner cannot prove that a patch carries no site information (a value can
//! be re-derived); human review by the issuer's named patch reviewer remains mandatory. The
//! scanner is a fail-closed floor, not a proof of non-interference.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use fmine_core::hash::{Digest32, sha256};
use fmine_evidence::{Refusal, RefusalCode};

use crate::AuthzError;
use crate::residency::{DataClass, ResidencyDecision, ResidencyRegistry};

/// Schema identifier for a private site overlay manifest (`bd-ou9p`).
pub const OVERLAY_MANIFEST_SCHEMA: &str = "fmine.site-overlay.v1";

/// Schema identifier for a single-line JSON patch audit record (`bd-ou9p`).
pub const PATCH_AUDIT_SCHEMA: &str = "fmine.overlay-patch-audit.v1";

/// Mandatory epistemic boundary statement attached to every patch audit report.
pub const OVERLAY_NO_CLAIM: &str = "A literal scanner cannot prove that a patch carries no site information (a value can be re-derived); human review by the issuer's named patch reviewer remains mandatory. The scanner is a fail-closed floor, not a non-interference proof.";

/// Decimal power-of-ten scale shifts caught when comparing patch literals against overlay constants
/// (`0`: exact, `±1`: deca/deci, `±2`: fraction ↔ percent, `±3`: t ↔ kt ↔ kg ↔ g, `±4`: bps ↔ frac,
/// `±6`: ppm ↔ frac / M ↔ unit).
const ALLOWED_SCALE_SHIFTS: [i32; 11] = [-6, -4, -3, -2, -1, 0, 1, 2, 3, 4, 6];

/// File extensions that represent raw site exports, binary tables, or archives and may never cross
/// from a private overlay into the public core repository.
const FORBIDDEN_DATA_EXTENSIONS: &[&str] = &[
    "xlsx", "xls", "xlsm", "xlsb", "ods", "pdf", "parquet", "arrow", "feather", "ipc", "las",
    "dxf", "dwg", "omf", "str", "dm", "bmf", "dat", "fmseg", "fjr", "sqlite", "sqlite3", "db",
    "zip", "gz", "tar", "tgz", "7z", "png", "jpg", "jpeg", "tif", "tiff", "bin",
];

/// Textual tabular/fixture extensions that must declare either an `fmine-gen` seed or a public
/// locator + SHA-256 citation inside the patch.
const TABULAR_FIXTURE_EXTENSIONS: &[&str] = &["csv", "tsv"];

/// One numeric constant stored in the private overlay's registries or fitted card parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayConstant {
    pub name: String,
    pub raw_value: String,
    pub unit: Option<String>,
}

/// Private site overlay manifest pinning the public core revision and private deny-list/constants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteOverlayManifest {
    pub schema: String,
    pub overlay_id: String,
    pub site_id: String,
    /// ISO-3166-1 alpha-2 country code where the site and overlay reside (e.g., `"ZM"`).
    pub origin_country: String,
    /// Exact 40-char (git SHA-1) or 64-char (SHA-256 / BLAKE3) lowercase hex public-core commit pin.
    pub pinned_core_revision: String,
    /// Site-specific registry/config paths kept strictly inside the private overlay.
    pub registry_files: BTreeSet<String>,
    /// Fitted card parameters and site constants scanned against outgoing patches.
    pub fitted_constants: Vec<OverlayConstant>,
    /// Site names, pit/plant aliases, and person names forbidden in outgoing patches.
    pub deny_identifiers: BTreeSet<String>,
    /// Issuer reviewer identifiers authorized under the data agreement (`BD-200`) to approve patches.
    pub allowed_reviewers: BTreeSet<String>,
}

/// One issuer reviewer approval record stored inside the private overlay approval register.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchApprovalRecord {
    pub approval_id: String,
    pub reviewer_id: String,
    pub overlay_id: String,
    pub core_revision: String,
    pub patch_digest: Digest32,
    pub approved_at_utc: String,
    pub revoked: bool,
}

/// Private register of reviewed patch approvals held inside the overlay (`bd-ou9p`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApprovalRegister {
    pub records: BTreeMap<String, PatchApprovalRecord>,
}

impl ApprovalRegister {
    /// Creates an empty approval register.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts an approval record after validating non-empty trimmed identifiers.
    pub fn register(&mut self, record: PatchApprovalRecord) -> Result<(), AuthzError> {
        validate_clean_token(&record.approval_id, "approval_id")?;
        validate_clean_token(&record.reviewer_id, "reviewer_id")?;
        validate_clean_token(&record.overlay_id, "overlay_id")?;
        validate_hex_commit(&record.core_revision, "core_revision")?;
        validate_clean_token(&record.approved_at_utc, "approved_at_utc")?;
        if self.records.contains_key(&record.approval_id) {
            return Err(AuthzError::HumanAuthorityRefused {
                detail: format!("duplicate approval_id '{}'", record.approval_id),
            });
        }
        self.records.insert(record.approval_id.clone(), record);
        Ok(())
    }
}

/// Candidate patch submitted for promotion from the private overlay to the public core repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PatchSubmission<'a> {
    pub patch_bytes: &'a [u8],
    pub approval_id: Option<&'a str>,
}

/// Specific taint or governance failure detected on an outgoing overlay patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaintFindingKind {
    MissingApprovalId,
    UnknownOrMismatchedApproval {
        detail: String,
    },
    RevokedApproval {
        approval_id: String,
    },
    FittedConstantLeak {
        constant_name: String,
        overlay_raw: String,
        matched_token: String,
        scale_shift_pow10: i32,
    },
    DenyIdentifierLeak {
        identifier: String,
        matched_excerpt: String,
    },
    ForbiddenDataFile {
        extension: String,
    },
    UnprovenancedFixture {
        path: String,
    },
    MalformedPatch {
        detail: String,
    },
}

impl TaintFindingKind {
    /// Stable snake_case machine tag for structured JSON logs.
    #[must_use]
    pub fn tag(&self) -> &'static str {
        match self {
            Self::MissingApprovalId => "missing_approval_id",
            Self::UnknownOrMismatchedApproval { .. } => "unknown_or_mismatched_approval",
            Self::RevokedApproval { .. } => "revoked_approval",
            Self::FittedConstantLeak { .. } => "fitted_constant_leak",
            Self::DenyIdentifierLeak { .. } => "deny_identifier_leak",
            Self::ForbiddenDataFile { .. } => "forbidden_data_file",
            Self::UnprovenancedFixture { .. } => "unprovenanced_fixture",
            Self::MalformedPatch { .. } => "malformed_patch",
        }
    }
}

/// One line-addressed finding produced by scanning an outgoing overlay patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaintFinding {
    /// Target file path in the unified diff, or `"<patch>"` for patch-level governance errors.
    pub file: String,
    /// 1-based line number in the patched target file (`0` for patch-level or file-header checks).
    pub line: usize,
    /// 1-based line number in the unified diff stream (`0` for patch-level checks).
    pub diff_line: usize,
    pub kind: TaintFindingKind,
    pub refusal: Refusal,
}

/// Deterministic audit report for one overlay-to-core patch evaluation (`bd-ou9p`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchAuditReport {
    pub schema: &'static str,
    pub overlay_id: String,
    pub core_revision: String,
    pub patch_digest: String,
    pub approval_id: Option<String>,
    pub reviewer_id: Option<String>,
    pub files_scanned: usize,
    pub added_lines_scanned: usize,
    pub approved: bool,
    pub findings: Vec<TaintFinding>,
    pub no_claim: &'static str,
}

impl PatchAuditReport {
    /// Renders one deterministic single-line JSON object containing `patch_digest`, `approval_id`,
    /// `refusals`, and audit metadata (`bd-ou9p` integration log contract).
    #[must_use]
    pub fn to_json_line(&self) -> String {
        let mut out = String::new();
        out.push_str("{\"schema\":\"");
        push_json_escaped(&mut out, self.schema);
        out.push_str("\",\"overlay_id\":\"");
        push_json_escaped(&mut out, &self.overlay_id);
        out.push_str("\",\"core_revision\":\"");
        push_json_escaped(&mut out, &self.core_revision);
        out.push_str("\",\"patch_digest\":\"");
        push_json_escaped(&mut out, &self.patch_digest);
        out.push_str("\",\"approval_id\":");
        match &self.approval_id {
            Some(id) => {
                out.push('"');
                push_json_escaped(&mut out, id);
                out.push('"');
            }
            None => out.push_str("null"),
        }
        out.push_str(",\"reviewer_id\":");
        match &self.reviewer_id {
            Some(id) => {
                out.push('"');
                push_json_escaped(&mut out, id);
                out.push('"');
            }
            None => out.push_str("null"),
        }
        let _ = write!(
            out,
            ",\"files_scanned\":{},\"added_lines_scanned\":{},\"approved\":{},\"refusals\":[",
            self.files_scanned, self.added_lines_scanned, self.approved
        );
        for (idx, f) in self.findings.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push_str("{\"file\":\"");
            push_json_escaped(&mut out, &f.file);
            let _ = write!(
                out,
                "\",\"line\":{},\"diff_line\":{},\"kind\":\"{}\",\"code\":\"{}\",\"what\":\"",
                f.line,
                f.diff_line,
                f.kind.tag(),
                f.refusal.code
            );
            push_json_escaped(&mut out, &f.refusal.what);
            out.push_str("\",\"fix\":\"");
            push_json_escaped(&mut out, f.refusal.fix);
            out.push_str("\"}");
        }
        out.push_str("],\"no_claim\":\"");
        push_json_escaped(&mut out, self.no_claim);
        out.push_str("\"}");
        out
    }
}

/// Verified public-core handoff payload returned ONLY when approval and taint checks both pass.
/// Carries strictly the patch bytes, digest, approval_id, pinned core revision, and audit JSON —
/// never overlay constants, private registries, or deny-list entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicCoreHandoff {
    patch_bytes: Vec<u8>,
    patch_digest: String,
    approval_id: String,
    core_revision: String,
    audit_json: String,
}

impl PublicCoreHandoff {
    #[must_use]
    pub fn patch_bytes(&self) -> &[u8] {
        &self.patch_bytes
    }

    #[must_use]
    pub fn patch_digest(&self) -> &str {
        &self.patch_digest
    }

    #[must_use]
    pub fn approval_id(&self) -> &str {
        &self.approval_id
    }

    #[must_use]
    pub fn core_revision(&self) -> &str {
        &self.core_revision
    }

    #[must_use]
    pub fn audit_json(&self) -> &str {
        &self.audit_json
    }
}

/// Validates that a [`SiteOverlayManifest`] is well-formed and pins an immutable core commit.
pub fn validate_overlay_manifest(manifest: &SiteOverlayManifest) -> Result<(), AuthzError> {
    if manifest.schema != OVERLAY_MANIFEST_SCHEMA {
        return Err(AuthzError::WireFormat {
            detail: format!(
                "unsupported overlay manifest schema '{}' (expected '{OVERLAY_MANIFEST_SCHEMA}')",
                manifest.schema
            ),
        });
    }
    validate_clean_token(&manifest.overlay_id, "overlay_id")?;
    validate_clean_token(&manifest.site_id, "site_id")?;
    if manifest.origin_country.len() != 2
        || !manifest
            .origin_country
            .bytes()
            .all(|b| b.is_ascii_uppercase())
    {
        return Err(AuthzError::WireFormat {
            detail: format!(
                "origin_country '{}' must be a 2-letter uppercase ISO-3166-1 code",
                manifest.origin_country
            ),
        });
    }
    validate_hex_commit(&manifest.pinned_core_revision, "pinned_core_revision")?;
    if manifest.allowed_reviewers.is_empty() {
        return Err(AuthzError::HumanAuthorityRefused {
            detail: "overlay manifest must declare at least one issuer patch reviewer".to_string(),
        });
    }
    for reviewer in &manifest.allowed_reviewers {
        validate_clean_token(reviewer, "allowed_reviewer")?;
    }
    for ident in &manifest.deny_identifiers {
        let compact = compact_alnum_lower(ident);
        if compact.len() < 3 {
            return Err(AuthzError::WireFormat {
                detail: format!(
                    "deny_identifier '{ident}' has fewer than 3 alphanumeric characters"
                ),
            });
        }
    }
    for constant in &manifest.fitted_constants {
        validate_clean_token(&constant.name, "constant.name")?;
        if parse_decimal_norm(&constant.raw_value).is_none() {
            return Err(AuthzError::WireFormat {
                detail: format!(
                    "fitted constant '{}' has unparseable numeric value '{}'",
                    constant.name, constant.raw_value
                ),
            });
        }
    }
    Ok(())
}

/// Verifies that hosting or replicating a private site overlay in `host_country` obeys
/// `registries/residency.toml` for both `DataClass::Personal` and `DataClass::Production`
/// (e.g., Zambia DPA 2021 s.70 in-country mandate `E514`).
pub fn validate_overlay_residency(
    manifest: &SiteOverlayManifest,
    host_country: &str,
    data_class: DataClass,
    registered_instruments: &BTreeSet<String>,
    registry: &ResidencyRegistry,
) -> Result<ResidencyDecision, AuthzError> {
    validate_overlay_manifest(manifest)?;
    let decision = registry.evaluate_transfer(
        &manifest.origin_country,
        data_class,
        host_country,
        false,
        registered_instruments,
    );
    match decision {
        ResidencyDecision::Allowed { .. } => Ok(decision),
        ResidencyDecision::Refused(err) => Err(err),
    }
}

/// Evaluates an outgoing unified-diff patch against `manifest` and `register`, returning a
/// complete deterministic [`PatchAuditReport`] (never silently dropping a finding).
pub fn audit_overlay_patch(
    manifest: &SiteOverlayManifest,
    register: &ApprovalRegister,
    submission: &PatchSubmission<'_>,
) -> Result<PatchAuditReport, AuthzError> {
    validate_overlay_manifest(manifest)?;

    let patch_digest_raw = sha256(submission.patch_bytes);
    let patch_digest = patch_digest_raw.to_hex();
    let mut findings: Vec<TaintFinding> = Vec::new();
    let mut approved_reviewer: Option<String> = None;

    // 1. Issuer reviewer approval check (no patch crosses without a valid, matching approval_id).
    let approval_id_clean = submission
        .approval_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    match &approval_id_clean {
        None => {
            findings.push(TaintFinding {
                file: "<patch>".to_string(),
                line: 0,
                diff_line: 0,
                kind: TaintFindingKind::MissingApprovalId,
                refusal: Refusal::new(
                    RefusalCode::MissingHumanToken304,
                    "no issuer reviewer approval_id supplied; no patch reaches the public repository without an approval id",
                ),
            });
        }
        Some(id) => match register.records.get(id) {
            None => {
                let detail = format!("approval_id '{id}' is not present in the private register");
                findings.push(TaintFinding {
                    file: "<patch>".to_string(),
                    line: 0,
                    diff_line: 0,
                    kind: TaintFindingKind::UnknownOrMismatchedApproval {
                        detail: detail.clone(),
                    },
                    refusal: Refusal::new(RefusalCode::MissingHumanToken304, detail),
                });
            }
            Some(rec) => {
                if rec.revoked {
                    findings.push(TaintFinding {
                        file: "<patch>".to_string(),
                        line: 0,
                        diff_line: 0,
                        kind: TaintFindingKind::RevokedApproval {
                            approval_id: id.clone(),
                        },
                        refusal: Refusal::new(
                            RefusalCode::MissingHumanToken304,
                            format!("approval_id '{id}' has been revoked"),
                        ),
                    });
                } else if !manifest.allowed_reviewers.contains(&rec.reviewer_id) {
                    let detail = format!(
                        "reviewer '{}' for approval_id '{id}' is not authorized in overlay '{}'",
                        rec.reviewer_id, manifest.overlay_id
                    );
                    findings.push(TaintFinding {
                        file: "<patch>".to_string(),
                        line: 0,
                        diff_line: 0,
                        kind: TaintFindingKind::UnknownOrMismatchedApproval {
                            detail: detail.clone(),
                        },
                        refusal: Refusal::new(RefusalCode::MissingHumanToken304, detail),
                    });
                } else if rec.overlay_id != manifest.overlay_id {
                    let detail = format!(
                        "approval_id '{id}' belongs to overlay '{}', not '{}'",
                        rec.overlay_id, manifest.overlay_id
                    );
                    findings.push(TaintFinding {
                        file: "<patch>".to_string(),
                        line: 0,
                        diff_line: 0,
                        kind: TaintFindingKind::UnknownOrMismatchedApproval {
                            detail: detail.clone(),
                        },
                        refusal: Refusal::new(RefusalCode::MissingHumanToken304, detail),
                    });
                } else if rec.core_revision != manifest.pinned_core_revision {
                    let detail = format!(
                        "approval_id '{id}' pinned core revision '{}', expected '{}'",
                        rec.core_revision, manifest.pinned_core_revision
                    );
                    findings.push(TaintFinding {
                        file: "<patch>".to_string(),
                        line: 0,
                        diff_line: 0,
                        kind: TaintFindingKind::UnknownOrMismatchedApproval {
                            detail: detail.clone(),
                        },
                        refusal: Refusal::new(RefusalCode::MissingHumanToken304, detail),
                    });
                } else if rec.patch_digest != patch_digest_raw {
                    let detail = format!(
                        "approval_id '{id}' digest '{}' does not match submitted patch digest '{patch_digest}'",
                        rec.patch_digest.to_hex()
                    );
                    findings.push(TaintFinding {
                        file: "<patch>".to_string(),
                        line: 0,
                        diff_line: 0,
                        kind: TaintFindingKind::UnknownOrMismatchedApproval {
                            detail: detail.clone(),
                        },
                        refusal: Refusal::new(RefusalCode::MissingHumanToken304, detail),
                    });
                } else {
                    approved_reviewer = Some(rec.reviewer_id.clone());
                }
            }
        },
    }

    // 2. Compile overlay constants and deny-list matchers once.
    let compiled_constants = compile_overlay_constants(&manifest.fitted_constants);
    let compiled_deny = compile_deny_list(manifest);

    // 3. Parse unified diff strictly as UTF-8.
    let Ok(patch_text) = std::str::from_utf8(submission.patch_bytes) else {
        findings.push(TaintFinding {
            file: "<patch>".to_string(),
            line: 0,
            diff_line: 0,
            kind: TaintFindingKind::MalformedPatch {
                detail: "patch bytes are not valid UTF-8 (binary payload refused)".to_string(),
            },
            refusal: Refusal::new(
                RefusalCode::MnpiWall301,
                "patch bytes are not valid UTF-8; binary data files cannot cross from a private overlay",
            ),
        });
        return Ok(PatchAuditReport {
            schema: PATCH_AUDIT_SCHEMA,
            overlay_id: manifest.overlay_id.clone(),
            core_revision: manifest.pinned_core_revision.clone(),
            patch_digest,
            approval_id: approval_id_clean,
            reviewer_id: approved_reviewer,
            files_scanned: 0,
            added_lines_scanned: 0,
            approved: false,
            findings,
            no_claim: OVERLAY_NO_CLAIM,
        });
    };

    let (parsed, had_any_file_header) = parse_unified_diff(patch_text, &mut findings);
    let mut added_lines_scanned = 0usize;

    for file in &parsed {
        // 3a. Refuse forbidden binary/export data files unconditionally.
        if let Some(ext) = forbidden_extension(&file.path) {
            findings.push(TaintFinding {
                file: file.path.clone(),
                line: file.first_added_line.unwrap_or(1),
                diff_line: file.header_diff_line,
                kind: TaintFindingKind::ForbiddenDataFile {
                    extension: ext.to_string(),
                },
                refusal: Refusal::new(
                    RefusalCode::MnpiWall301,
                    format!(
                        "{}:{}: data file with extension '.{ext}' cannot cross from a private overlay",
                        file.path,
                        file.first_added_line.unwrap_or(1)
                    ),
                ),
            });
        }
        if file.is_binary {
            findings.push(TaintFinding {
                file: file.path.clone(),
                line: 1,
                diff_line: file.header_diff_line,
                kind: TaintFindingKind::ForbiddenDataFile {
                    extension: "binary".to_string(),
                },
                refusal: Refusal::new(
                    RefusalCode::MnpiWall301,
                    format!(
                        "{}:1: binary diff cannot cross from a private overlay",
                        file.path
                    ),
                ),
            });
        }

        // 3b. Scan the target file path itself for deny-list identifiers.
        for deny in &compiled_deny {
            if matches_deny_identifier(&file.path, deny) {
                findings.push(TaintFinding {
                    file: file.path.clone(),
                    line: 1,
                    diff_line: file.header_diff_line,
                    kind: TaintFindingKind::DenyIdentifierLeak {
                        identifier: deny.original.clone(),
                        matched_excerpt: file.path.clone(),
                    },
                    refusal: Refusal::new(
                        RefusalCode::MnpiWall301,
                        format!(
                            "{}:1: path matches overlay deny-list identifier '{}'",
                            file.path, deny.original
                        ),
                    ),
                });
            }
        }

        // 3c. Require explicit `fmine-gen` seed or public locator provenance on tabular/fixture files.
        if requires_fixture_provenance(&file.path) && !has_fixture_provenance(&file.added_lines) {
            let line = file.first_added_line.unwrap_or(1);
            let diff_line = file
                .added_lines
                .first()
                .map_or(file.header_diff_line, |l| l.diff_line);
            findings.push(TaintFinding {
                file: file.path.clone(),
                line,
                diff_line,
                kind: TaintFindingKind::UnprovenancedFixture {
                    path: file.path.clone(),
                },
                refusal: Refusal::new(
                    RefusalCode::MnpiWall301,
                    format!(
                        "{}:{}: fixture/CSV file lacks both an fmine-gen seed declaration and a public locator + sha256 citation",
                        file.path, line
                    ),
                ),
            });
        }

        // 3d. Scan every added line for deny-list identifiers and normalized overlay constants.
        for added in &file.added_lines {
            added_lines_scanned = added_lines_scanned.saturating_add(1);
            for deny in &compiled_deny {
                if matches_deny_identifier(&added.text, deny) {
                    findings.push(TaintFinding {
                        file: file.path.clone(),
                        line: added.new_line,
                        diff_line: added.diff_line,
                        kind: TaintFindingKind::DenyIdentifierLeak {
                            identifier: deny.original.clone(),
                            matched_excerpt: truncate_excerpt(&added.text, 96),
                        },
                        refusal: Refusal::new(
                            RefusalCode::MnpiWall301,
                            format!(
                                "{}:{}: added line matches overlay deny-list identifier '{}'",
                                file.path, added.new_line, deny.original
                            ),
                        ),
                    });
                }
            }

            scan_line_for_overlay_constants(&file.path, added, &compiled_constants, &mut findings);
        }
    }

    if !had_any_file_header
        && findings
            .iter()
            .all(|f| !matches!(f.kind, TaintFindingKind::MalformedPatch { .. }))
    {
        findings.push(TaintFinding {
            file: "<patch>".to_string(),
            line: 0,
            diff_line: 0,
            kind: TaintFindingKind::MalformedPatch {
                detail: "unified diff contains no file patches".to_string(),
            },
            refusal: Refusal::new(
                RefusalCode::DigestMismatch505,
                "unified diff contains no file headers (---/+++)",
            ),
        });
    }

    let approved = findings.is_empty() && approved_reviewer.is_some();
    Ok(PatchAuditReport {
        schema: PATCH_AUDIT_SCHEMA,
        overlay_id: manifest.overlay_id.clone(),
        core_revision: manifest.pinned_core_revision.clone(),
        patch_digest,
        approval_id: approval_id_clean,
        reviewer_id: approved_reviewer,
        files_scanned: parsed.len(),
        added_lines_scanned,
        approved,
        findings,
        no_claim: OVERLAY_NO_CLAIM,
    })
}

/// Gate function that prepares a [`PublicCoreHandoff`] ONLY when the patch carries a valid
/// issuer reviewer approval and passes every taint check with zero findings.
pub fn prepare_public_handoff(
    manifest: &SiteOverlayManifest,
    register: &ApprovalRegister,
    submission: &PatchSubmission<'_>,
) -> Result<Result<PublicCoreHandoff, PatchAuditReport>, AuthzError> {
    let report = audit_overlay_patch(manifest, register, submission)?;
    if !report.approved {
        return Ok(Err(report));
    }
    let Some(approval_id) = report.approval_id.clone() else {
        return Ok(Err(report));
    };
    let audit_json = report.to_json_line();
    Ok(Ok(PublicCoreHandoff {
        patch_bytes: submission.patch_bytes.to_vec(),
        patch_digest: report.patch_digest,
        approval_id,
        core_revision: report.core_revision,
        audit_json,
    }))
}

// ---------------------------------------------------------------------------
// Exact decimal & rational normalization
// ---------------------------------------------------------------------------

/// Canonical positive decimal representation `mantissa * 10^exp10` with trailing zeros stripped
/// from `mantissa` (or `mantissa == 0, exp10 == 0` for zero).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DecimalNorm {
    mantissa: u128,
    exp10: i32,
    is_integer_literal: bool,
}

#[derive(Debug, Clone)]
struct CompiledConstant {
    name: String,
    raw_value: String,
    norm: DecimalNorm,
}

#[derive(Debug, Clone)]
struct CompiledDeny {
    original: String,
    words: Vec<String>,
    compact: String,
}

#[derive(Debug, Clone)]
struct AddedLine {
    new_line: usize,
    diff_line: usize,
    text: String,
}

#[derive(Debug, Clone)]
struct ParsedDiffFile {
    path: String,
    header_diff_line: usize,
    is_binary: bool,
    first_added_line: Option<usize>,
    added_lines: Vec<AddedLine>,
}

fn compile_overlay_constants(constants: &[OverlayConstant]) -> Vec<CompiledConstant> {
    let mut out = Vec::new();
    for c in constants {
        if let Some(norm) = parse_decimal_norm(&c.raw_value)
            && norm.mantissa != 0
        {
            out.push(CompiledConstant {
                name: c.name.clone(),
                raw_value: c.raw_value.clone(),
                norm,
            });
        }
    }
    out
}

fn compile_deny_list(manifest: &SiteOverlayManifest) -> Vec<CompiledDeny> {
    let mut unique: BTreeSet<String> = manifest.deny_identifiers.clone();
    unique.insert(manifest.site_id.clone());
    unique
        .into_iter()
        .filter_map(|original| {
            let compact = compact_alnum_lower(&original);
            if compact.len() < 3 {
                return None;
            }
            let words = split_alnum_words_lower(&original);
            Some(CompiledDeny {
                original,
                words,
                compact,
            })
        })
        .collect()
}

fn parse_decimal_norm(raw: &str) -> Option<DecimalNorm> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let s = s
        .strip_prefix('+')
        .or_else(|| s.strip_prefix('-'))
        .unwrap_or(s);
    let s = strip_numeric_suffix(s);
    if s.is_empty() {
        return None;
    }

    let (mantissa_part, exp_part) = match s.find(['e', 'E']) {
        Some(idx) => (&s[..idx], Some(&s[idx + 1..])),
        None => (s, None),
    };
    let mut exp10: i32 = match exp_part {
        Some(ep) => {
            let cleaned: String = ep.chars().filter(|&c| c != '_').collect();
            cleaned.parse::<i32>().ok()?
        }
        None => 0,
    };
    if !(-18..=18).contains(&exp10) {
        return None;
    }

    let is_integer_literal = !mantissa_part.contains('.') && exp_part.is_none();
    let mut dot_seen = false;
    let mut digits_seen = false;
    let mut frac_digits: i32 = 0;
    let mut mantissa: u128 = 0;

    for ch in mantissa_part.chars() {
        match ch {
            '0'..='9' => {
                digits_seen = true;
                let d = u128::from((ch as u8) - b'0');
                mantissa = mantissa.checked_mul(10)?.checked_add(d)?;
                if dot_seen {
                    frac_digits = frac_digits.checked_add(1)?;
                }
            }
            '.' => {
                if dot_seen {
                    return None;
                }
                dot_seen = true;
            }
            '_' => {}
            _ => return None,
        }
    }
    if !digits_seen {
        return None;
    }
    if mantissa == 0 {
        return Some(DecimalNorm {
            mantissa: 0,
            exp10: 0,
            is_integer_literal,
        });
    }
    exp10 = exp10.checked_sub(frac_digits)?;
    while mantissa.is_multiple_of(10) {
        mantissa /= 10;
        exp10 = exp10.checked_add(1)?;
    }
    Some(DecimalNorm {
        mantissa,
        exp10,
        is_integer_literal,
    })
}

fn strip_numeric_suffix(s: &str) -> &str {
    for suffix in [
        "f64", "f32", "i128", "u128", "i64", "u64", "i32", "u32", "i16", "u16", "i8", "u8",
        "isize", "usize", "%",
    ] {
        if let Some(head) = s.strip_suffix(suffix) {
            let trimmed = head.trim_end_matches('_');
            if !trimmed.is_empty() && trimmed.as_bytes().last().is_some_and(u8::is_ascii_digit) {
                return trimmed;
            }
        }
    }
    s
}

/// Checks whether a candidate decimal literal matches an overlay constant either directly or via
/// an admissible unit power-of-10 rescaling (`0.9115` vs `91.15`, `9.115e-1`, etc.).
fn decimal_matches_constant(candidate: DecimalNorm, target: DecimalNorm) -> Option<i32> {
    if candidate.mantissa == 0 || target.mantissa == 0 || candidate.mantissa != target.mantissa {
        return None;
    }
    let shift = candidate.exp10.checked_sub(target.exp10)?;
    if target.mantissa >= 10 {
        if ALLOWED_SCALE_SHIFTS.contains(&shift) {
            return Some(shift);
        }
    } else {
        // Single-significant-digit constants (e.g. `0.8`, `50`): avoid flagging benign loop counters
        // (`0..9`, `10`, `100`, `1000`) while still catching exact fractional matches or `% <-> frac`.
        if shift == 0 && !candidate.is_integer_literal {
            return Some(0);
        }
        if (shift == -2 || shift == 2) && !candidate.is_integer_literal {
            return Some(shift);
        }
    }
    None
}

/// Checks whether an exact rational `num / den` (`den > 1`) equals `target * 10^shift` for an
/// admissible unit shift (catches reduced fractions like `1823 / 2000 == 0.9115 == 91.15%`).
fn rational_matches_constant(num: u128, den: u128, target: DecimalNorm) -> Option<i32> {
    if num == 0 || den <= 1 || target.mantissa == 0 {
        return None;
    }
    let shifts: &[i32] = if target.mantissa >= 10 {
        &ALLOWED_SCALE_SHIFTS
    } else {
        &[-2, 0, 2]
    };
    for &shift in shifts {
        let total_exp = target.exp10.checked_add(shift)?;
        let matches = if total_exp >= 0 {
            let pow = pow10_u128(total_exp as u32)?;
            let rhs = target.mantissa.checked_mul(pow)?.checked_mul(den)?;
            num == rhs
        } else {
            let pow = pow10_u128((-total_exp) as u32)?;
            let lhs = num.checked_mul(pow)?;
            let rhs = target.mantissa.checked_mul(den)?;
            lhs == rhs
        };
        if matches {
            return Some(shift);
        }
    }
    None
}

fn pow10_u128(exp: u32) -> Option<u128> {
    if exp > 38 {
        return None;
    }
    10_u128.checked_pow(exp)
}

fn scan_line_for_overlay_constants(
    file: &str,
    added: &AddedLine,
    constants: &[CompiledConstant],
    findings: &mut Vec<TaintFinding>,
) {
    if constants.is_empty() {
        return;
    }
    let mut emitted_names: BTreeSet<String> = BTreeSet::new();

    // Pass 1: Standalone decimal & scientific literals.
    for token in extract_numeric_tokens(&added.text) {
        if let Some(norm) = parse_decimal_norm(&token) {
            for c in constants {
                if let Some(shift) = decimal_matches_constant(norm, c.norm)
                    && emitted_names.insert(c.name.clone())
                {
                    findings.push(TaintFinding {
                        file: file.to_string(),
                        line: added.new_line,
                        diff_line: added.diff_line,
                        kind: TaintFindingKind::FittedConstantLeak {
                            constant_name: c.name.clone(),
                            overlay_raw: c.raw_value.clone(),
                            matched_token: token.clone(),
                            scale_shift_pow10: shift,
                        },
                        refusal: Refusal::new(
                            RefusalCode::MnpiWall301,
                            format!(
                                "{}:{}: numeric literal '{}' matches overlay constant '{}' ({}, scale 10^{})",
                                file, added.new_line, token, c.name, c.raw_value, shift
                            ),
                        ),
                    });
                }
            }
        }
    }

    // Pass 2: Explicit integer rational pairs (`1823 / 2000` or `new(1823, 2000)`).
    for (num, den, repr) in extract_rational_pairs(&added.text) {
        for c in constants {
            if let Some(shift) = rational_matches_constant(num, den, c.norm)
                && emitted_names.insert(c.name.clone())
            {
                findings.push(TaintFinding {
                    file: file.to_string(),
                    line: added.new_line,
                    diff_line: added.diff_line,
                    kind: TaintFindingKind::FittedConstantLeak {
                        constant_name: c.name.clone(),
                        overlay_raw: c.raw_value.clone(),
                        matched_token: repr.clone(),
                        scale_shift_pow10: shift,
                    },
                    refusal: Refusal::new(
                        RefusalCode::MnpiWall301,
                        format!(
                            "{}:{}: rational '{}' matches overlay constant '{}' ({}, scale 10^{})",
                            file, added.new_line, repr, c.name, c.raw_value, shift
                        ),
                    ),
                });
            }
        }
    }
}

/// Extracts standalone numeric literal tokens from a line of code or fixture text while skipping
/// hex hashes (`0x...`), ISO dates (`YYYY-MM-DD`), dotted semver strings (`1.2.3`), and numbers
/// glued to identifiers (`var1`, `col_2`, `E514`).
fn extract_numeric_tokens(line: &str) -> Vec<String> {
    let bytes = line.as_bytes();
    let n = bytes.len();
    let mut out = Vec::new();
    let mut i = 0usize;

    while i < n {
        let leading_dot = bytes[i] == b'.'
            && i + 1 < n
            && bytes[i + 1].is_ascii_digit()
            && (i == 0
                || (!bytes[i - 1].is_ascii_alphanumeric()
                    && bytes[i - 1] != b'_'
                    && bytes[i - 1] != b'.'));
        if !bytes[i].is_ascii_digit() && !leading_dot {
            i += 1;
            continue;
        }
        // Skip hex literals like `0xdeadbeef` or numbers attached to identifiers/hex digests.
        if !leading_dot && i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_') {
            while i < n && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            continue;
        }
        if !leading_dot
            && bytes[i] == b'0'
            && i + 1 < n
            && matches!(bytes[i + 1], b'x' | b'X' | b'b' | b'B' | b'o' | b'O')
        {
            i += 2;
            while i < n && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            continue;
        }
        // Skip ISO date tokens `YYYY-MM-DD` so calendar dates are not misread as constants.
        if !leading_dot && is_iso_date_at(bytes, i) {
            i += 10;
            continue;
        }

        let start = i;
        let mut dot_count = 0usize;
        if leading_dot {
            dot_count = 1;
            i += 1;
            while i < n && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                i += 1;
            }
            while i + 1 < n && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
                dot_count += 1;
                i += 1;
                while i < n && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                    i += 1;
                }
            }
        } else {
            while i < n && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                i += 1;
            }
            // Fractional part `.digits`, excluding Rust ranges `..` and semver `a.b.c`.
            if i + 1 < n && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
                dot_count += 1;
                i += 1;
                while i < n && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                    i += 1;
                }
                while i + 1 < n && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
                    dot_count += 1;
                    i += 1;
                    while i < n && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                        i += 1;
                    }
                }
            }
        }
        if dot_count > 1 {
            continue;
        }
        // Optional scientific exponent `e[+-]?digits`.
        if i < n && matches!(bytes[i], b'e' | b'E') {
            let save = i;
            i += 1;
            if i < n && matches!(bytes[i], b'+' | b'-') {
                i += 1;
            }
            let exp_start = i;
            while i < n && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                i += 1;
            }
            if i == exp_start {
                i = save;
            }
        }
        // Optional Rust numeric suffix or `%`.
        let suffix_start = i;
        if i < n && bytes[i] == b'%' {
            i += 1;
        } else if i < n && bytes[i].is_ascii_alphabetic() {
            while i < n && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let suffix = &line[suffix_start..i];
            if !matches!(
                suffix,
                "f64"
                    | "f32"
                    | "i128"
                    | "u128"
                    | "i64"
                    | "u64"
                    | "i32"
                    | "u32"
                    | "i16"
                    | "u16"
                    | "i8"
                    | "u8"
                    | "isize"
                    | "usize"
            ) {
                // Attached to an unknown word or hex hash digest -> skip token.
                continue;
            }
        }

        let token = &line[start..i];
        // Skip bare 40- or 64-digit all-decimal SHA digests without dropping large numeric constants.
        if (token.len() == 40 || token.len() == 64) && token.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        out.push(token.to_string());
    }
    out
}

fn is_iso_date_at(bytes: &[u8], i: usize) -> bool {
    if i + 10 > bytes.len() {
        return false;
    }
    let slice = &bytes[i..i + 10];
    slice[0..4].iter().all(u8::is_ascii_digit)
        && slice[4] == b'-'
        && slice[5..7].iter().all(u8::is_ascii_digit)
        && slice[7] == b'-'
        && slice[8..10].iter().all(u8::is_ascii_digit)
}

/// Extracts explicit integer ratio pairs (`a / b` and `new(a, b)`) for exact rational matching.
fn extract_rational_pairs(line: &str) -> Vec<(u128, u128, String)> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let n = bytes.len();

    // Pattern A: `<int> / <int>`
    let mut i = 0usize;
    while i < n {
        if bytes[i] == b'/' {
            // Skip `//` comments and `/*` block comments.
            if (i + 1 < n && matches!(bytes[i + 1], b'/' | b'*'))
                || (i > 0 && matches!(bytes[i - 1], b'/' | b'*'))
            {
                i += 1;
                continue;
            }
            if let (Some((num, num_str)), Some((den, den_str))) =
                (read_u128_before(line, i), read_u128_after(line, i + 1))
                && den > 1
            {
                out.push((num, den, format!("{num_str}/{den_str}")));
            }
        }
        i += 1;
    }

    // Pattern B: rational constructors (`new(a, b)`, `from_ratio(a, b)`, `ratio(a, b)`).
    for ctor in ["new(", "from_ratio(", "ratio("] {
        let mut cursor = 0usize;
        while let Some(rel) = line[cursor..].find(ctor) {
            let open = cursor + rel + ctor.len();
            if let Some(close_rel) = line[open..].find(')') {
                let inside = &line[open..open + close_rel];
                if let Some((lhs, rhs)) = inside.split_once(',')
                    && !rhs.contains(',')
                    && let (Some(num), Some(den)) = (parse_plain_u128(lhs), parse_plain_u128(rhs))
                    && den > 1
                {
                    out.push((num, den, format!("{ctor}{}, {})", lhs.trim(), rhs.trim())));
                }
                cursor = open + close_rel + 1;
            } else {
                break;
            }
        }
    }
    out
}

fn read_u128_before(line: &str, slash: usize) -> Option<(u128, &str)> {
    let bytes = line.as_bytes();
    let mut end = slash;
    while end > 0 && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        start -= 1;
    }
    if start == end {
        return None;
    }
    if start > 0 && bytes[start - 1] == b'.' {
        return None;
    }
    let tok = &line[start..end];
    Some((parse_plain_u128(tok)?, tok))
}

fn read_u128_after(line: &str, after_slash: usize) -> Option<(u128, &str)> {
    let bytes = line.as_bytes();
    let n = bytes.len();
    let mut start = after_slash;
    while start < n && bytes[start].is_ascii_whitespace() {
        start += 1;
    }
    let mut end = start;
    while end < n && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
        end += 1;
    }
    if start == end {
        return None;
    }
    if end < n && bytes[end] == b'.' {
        return None;
    }
    let tok = &line[start..end];
    Some((parse_plain_u128(tok)?, tok))
}

fn parse_plain_u128(raw: &str) -> Option<u128> {
    let s = raw.trim();
    let s = s
        .strip_prefix('+')
        .or_else(|| s.strip_prefix('-'))
        .unwrap_or(s);
    let s = strip_numeric_suffix(s);
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit() || b == b'_') {
        return None;
    }
    let digits: String = s.chars().filter(|&c| c != '_').collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse::<u128>().ok()
}

// ---------------------------------------------------------------------------
// Deny-list identifier matching
// ---------------------------------------------------------------------------

fn compact_alnum_lower(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn split_alnum_words_lower(s: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            if ch.is_ascii_uppercase() && prev_lower && !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            prev_lower = ch.is_ascii_lowercase();
            cur.push(ch.to_ascii_lowercase());
        } else if !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
            prev_lower = false;
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

fn matches_deny_identifier(text: &str, deny: &CompiledDeny) -> bool {
    if deny.words.is_empty() {
        return false;
    }
    // 1. Word-sequence match across CamelCase, snake_case, kebab-case, and whitespace boundaries.
    let text_words = split_alnum_words_lower(text);
    if deny.words.len() == 1 {
        let needle = &deny.words[0];
        if text_words
            .iter()
            .any(|w| w == needle || (needle.len() >= 5 && w.contains(needle)))
        {
            return true;
        }
    } else if text_words.len() >= deny.words.len()
        && text_words
            .windows(deny.words.len())
            .any(|win| win == deny.words.as_slice())
    {
        return true;
    }
    // 2. Compact alphanumeric substring match for multi-word names written without separators
    //    (e.g., `JaneDoe` or `janedoe` matching `"Jane Doe"`).
    deny.compact.len() >= 6 && compact_alnum_lower(text).contains(&deny.compact)
}

// ---------------------------------------------------------------------------
// Unified diff parser & fixture provenance rules
// ---------------------------------------------------------------------------

fn parse_unified_diff(text: &str, findings: &mut Vec<TaintFinding>) -> (Vec<ParsedDiffFile>, bool) {
    let mut files: Vec<ParsedDiffFile> = Vec::new();
    let mut current: Option<ParsedDiffFile> = None;
    let mut had_any_file_header = false;
    let mut current_new_line: usize = 0;
    let mut in_hunk = false;

    for (idx, raw_line) in text.lines().enumerate() {
        let diff_line = idx + 1;
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);

        if let Some(rest) = line.strip_prefix("diff --git ") {
            if let Some(prev) = current.take() {
                files.push(prev);
            }
            had_any_file_header = true;
            in_hunk = false;
            current_new_line = 0;
            let path = parse_git_diff_b_path(rest);
            current = Some(ParsedDiffFile {
                path,
                header_diff_line: diff_line,
                is_binary: false,
                first_added_line: None,
                added_lines: Vec::new(),
            });
            continue;
        }

        if line == "GIT binary patch"
            || (line.starts_with("Binary files ") && line.ends_with(" differ"))
        {
            had_any_file_header = true;
            if let Some(cur) = current.as_mut() {
                cur.is_binary = true;
            } else {
                files.push(ParsedDiffFile {
                    path: "<binary>".to_string(),
                    header_diff_line: diff_line,
                    is_binary: true,
                    first_added_line: Some(1),
                    added_lines: Vec::new(),
                });
            }
            in_hunk = false;
            continue;
        }

        if line.starts_with("--- ") {
            in_hunk = false;
            continue;
        }

        if let Some(rest) = line.strip_prefix("+++ ") {
            had_any_file_header = true;
            in_hunk = false;
            current_new_line = 0;
            let cleaned = clean_diff_path(rest);
            if cleaned == "/dev/null" {
                // Pure file deletion adds zero lines and introduces zero site files; do not scan
                // the deleted filename as an added data/fixture file.
                current = None;
                continue;
            }
            if let Some(cur) = current.as_mut() {
                cur.path = cleaned;
                cur.header_diff_line = diff_line;
            } else {
                current = Some(ParsedDiffFile {
                    path: cleaned,
                    header_diff_line: diff_line,
                    is_binary: false,
                    first_added_line: None,
                    added_lines: Vec::new(),
                });
            }
            continue;
        }

        if line.starts_with("@@ ") {
            match parse_hunk_new_start(line) {
                Some(start) => {
                    current_new_line = start;
                    in_hunk = true;
                }
                None => {
                    let file_name = current
                        .as_ref()
                        .map_or_else(|| "<patch>".to_string(), |c| c.path.clone());
                    findings.push(TaintFinding {
                        file: file_name,
                        line: 0,
                        diff_line,
                        kind: TaintFindingKind::MalformedPatch {
                            detail: format!("unparseable unified diff hunk header: {line}"),
                        },
                        refusal: Refusal::new(
                            RefusalCode::DigestMismatch505,
                            format!("diff line {diff_line}: malformed hunk header '{line}'"),
                        ),
                    });
                    in_hunk = false;
                }
            }
            continue;
        }

        if !in_hunk {
            continue;
        }

        if let Some(added_text) = line.strip_prefix('+') {
            if let Some(cur) = current.as_mut() {
                if cur.first_added_line.is_none() {
                    cur.first_added_line = Some(current_new_line);
                }
                cur.added_lines.push(AddedLine {
                    new_line: current_new_line,
                    diff_line,
                    text: added_text.to_string(),
                });
            } else {
                findings.push(TaintFinding {
                    file: "<patch>".to_string(),
                    line: 0,
                    diff_line,
                    kind: TaintFindingKind::MalformedPatch {
                        detail: "added line encountered outside an active target file (e.g., after +++ /dev/null)".to_string(),
                    },
                    refusal: Refusal::new(
                        RefusalCode::DigestMismatch505,
                        format!("diff line {diff_line}: added line after +++ /dev/null refused fail-closed"),
                    ),
                });
            }
            current_new_line = current_new_line.saturating_add(1);
        } else if line.starts_with(' ') {
            current_new_line = current_new_line.saturating_add(1);
        }
        // '-' deleted lines and '\ No newline at end of file' do not advance `current_new_line`.
    }

    if let Some(last) = current.take() {
        files.push(last);
    }
    (files, had_any_file_header)
}

fn parse_git_diff_b_path(rest: &str) -> String {
    if let Some((_, b_side)) = rest.rsplit_once(" b/") {
        return b_side.trim().trim_matches('"').to_string();
    }
    rest.split_whitespace()
        .last()
        .map(clean_diff_path)
        .unwrap_or_else(|| "<unknown>".to_string())
}

fn clean_diff_path(raw: &str) -> String {
    let trimmed = raw
        .split('\t')
        .next()
        .unwrap_or(raw)
        .trim()
        .trim_matches('"');
    trimmed
        .strip_prefix("b/")
        .or_else(|| trimmed.strip_prefix("a/"))
        .unwrap_or(trimmed)
        .to_string()
}

fn parse_hunk_new_start(line: &str) -> Option<usize> {
    let plus_pos = line.find('+')?;
    let after_plus = &line[plus_pos + 1..];
    let digits: String = after_plus
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        return None;
    }
    let parsed = digits.parse::<usize>().ok()?;
    Some(parsed.max(1))
}

fn file_extension_lower(path: &str) -> Option<String> {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    let (_, ext) = file_name.rsplit_once('.')?;
    if ext.is_empty() {
        None
    } else {
        Some(ext.to_ascii_lowercase())
    }
}

fn forbidden_extension(path: &str) -> Option<&'static str> {
    let ext = file_extension_lower(path)?;
    FORBIDDEN_DATA_EXTENSIONS
        .iter()
        .copied()
        .find(|&f| f == ext.as_str())
}

fn requires_fixture_provenance(path: &str) -> bool {
    let Some(ext) = file_extension_lower(path) else {
        return false;
    };
    if TABULAR_FIXTURE_EXTENSIONS.contains(&ext.as_str()) {
        return true;
    }
    let lower_path = path.to_ascii_lowercase();
    let in_fixture_dir = lower_path.contains("/fixtures/")
        || lower_path.starts_with("fixtures/")
        || lower_path.contains("/testdata/")
        || lower_path.starts_with("testdata/");
    in_fixture_dir && matches!(ext.as_str(), "toml" | "json" | "txt")
}

/// Returns `true` iff the added lines declare either:
/// - an `fmine-gen` synthetic generator provenance + seed (`fmine-gen` / `fmine_gen` and `seed`), OR
/// - a public source locator (`public-locator` / `source_locator` / `locator`) AND a 64-hex SHA-256.
fn has_fixture_provenance(added_lines: &[AddedLine]) -> bool {
    let mut has_gen = false;
    let mut has_seed = false;
    let mut has_locator = false;
    let mut has_sha256 = false;

    for line in added_lines {
        let lower = line.text.to_ascii_lowercase();
        if lower.contains("fmine-gen") || lower.contains("fmine_gen") {
            has_gen = true;
        }
        if has_nonempty_marker_value(
            &lower,
            &["seed=", "seed:", "seed =", "rng_seed=", "rng_seed:"],
        ) {
            has_seed = true;
        }
        if has_nonempty_marker_value(
            &lower,
            &[
                "public-locator:",
                "public_locator:",
                "source_locator:",
                "locator:",
                "locator =",
            ],
        ) {
            has_locator = true;
        }
        if contains_nonzero_hex64(&lower) {
            has_sha256 = true;
        }
    }
    (has_gen && has_seed) || (has_locator && has_sha256)
}

fn has_nonempty_marker_value(lower: &str, markers: &[&str]) -> bool {
    for &marker in markers {
        if let Some(pos) = lower.find(marker) {
            let tail = lower[pos + marker.len()..].trim_start();
            let val_char = tail.trim_start_matches(['"', '\'']).chars().next();
            if val_char.is_some_and(|c| c.is_ascii_alphanumeric()) {
                return true;
            }
        }
    }
    false
}

fn contains_nonzero_hex64(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut run = 0usize;
    let mut any_nonzero = false;
    for (idx, &b) in bytes.iter().enumerate() {
        if b.is_ascii_hexdigit() {
            run += 1;
            if b != b'0' {
                any_nonzero = true;
            }
            if run == 64 && any_nonzero {
                let next_is_hex = bytes.get(idx + 1).is_some_and(u8::is_ascii_hexdigit);
                if !next_is_hex {
                    return true;
                }
            }
        } else {
            run = 0;
            any_nonzero = false;
        }
    }
    false
}

fn validate_clean_token(value: &str, field: &str) -> Result<(), AuthzError> {
    if value.is_empty()
        || value.len() > 256
        || value.trim() != value
        || value.chars().any(char::is_control)
    {
        return Err(AuthzError::WireFormat {
            detail: format!("invalid {field} '{value}'"),
        });
    }
    Ok(())
}

fn validate_hex_commit(value: &str, field: &str) -> Result<(), AuthzError> {
    let ok_len = value.len() == 40 || value.len() == 64;
    let ok_hex = value
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !ok_len || !ok_hex {
        return Err(AuthzError::WireFormat {
            detail: format!(
                "{field} '{value}' must be an exact 40-char or 64-char lowercase hex commit digest"
            ),
        });
    }
    Ok(())
}

fn truncate_excerpt(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    let mut out = String::new();
    for (idx, ch) in trimmed.chars().enumerate() {
        if idx >= max_chars {
            out.push_str("...");
            break;
        }
        out.push(ch);
    }
    out
}

fn push_json_escaped(out: &mut String, s: &str) {
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const PINNED_CORE: &str = "0123456789abcdef0123456789abcdef01234567";

    fn sample_manifest() -> SiteOverlayManifest {
        SiteOverlayManifest {
            schema: OVERLAY_MANIFEST_SCHEMA.to_string(),
            overlay_id: "overlay-synth-alpha-v1".to_string(),
            site_id: "synth_kestrel_copper".to_string(),
            origin_country: "ZM".to_string(),
            pinned_core_revision: PINNED_CORE.to_string(),
            registry_files: BTreeSet::from([
                "registries/site_profile.toml".to_string(),
                "registries/ffactors.toml".to_string(),
            ]),
            fitted_constants: vec![
                OverlayConstant {
                    name: "flotation_recovery_pct".to_string(),
                    raw_value: "91.15".to_string(),
                    unit: Some("wt_pct".to_string()),
                },
                OverlayConstant {
                    name: "f1_tonnage_factor".to_string(),
                    raw_value: "1.0742".to_string(),
                    unit: None,
                },
            ],
            deny_identifiers: BTreeSet::from([
                "Kestrel Pit".to_string(),
                "Amina Banda".to_string(),
                "Malundwe".to_string(),
            ]),
            allowed_reviewers: BTreeSet::from(["issuer.qp.reviewer".to_string()]),
        }
    }

    fn register_approval(
        manifest: &SiteOverlayManifest,
        patch: &[u8],
        approval_id: &str,
        revoked: bool,
    ) -> ApprovalRegister {
        let mut reg = ApprovalRegister::new();
        reg.register(PatchApprovalRecord {
            approval_id: approval_id.to_string(),
            reviewer_id: "issuer.qp.reviewer".to_string(),
            overlay_id: manifest.overlay_id.clone(),
            core_revision: manifest.pinned_core_revision.clone(),
            patch_digest: sha256(patch),
            approved_at_utc: "2026-12-01T12:00:00Z".to_string(),
            revoked,
        })
        .expect("register approval");
        reg
    }

    #[test]
    fn clean_patch_with_seeded_fixture_and_valid_approval_passes_and_emits_audit_json() {
        let manifest = sample_manifest();
        let patch = concat!(
            "diff --git a/crates/fmine-plant/src/fix.rs b/crates/fmine-plant/src/fix.rs\n",
            "--- a/crates/fmine-plant/src/fix.rs\n",
            "+++ b/crates/fmine-plant/src/fix.rs\n",
            "@@ -10,3 +10,5 @@\n",
            " pub fn guarded_ratio(num: i128, den: i128) -> Option<i128> {\n",
            "+    if den <= 0 {\n",
            "+        return None;\n",
            "+    }\n",
            "     Some(num / den)\n",
            "diff --git a/tests/fixtures/synthetic_recovery.csv b/tests/fixtures/synthetic_recovery.csv\n",
            "--- /dev/null\n",
            "+++ b/tests/fixtures/synthetic_recovery.csv\n",
            "@@ -0,0 +1,3 @@\n",
            "+# generator: fmine-gen, seed=4201\n",
            "+stream,dry_tonnes,cu_pct\n",
            "+feed,1000,0.50\n",
        );
        let reg = register_approval(&manifest, patch.as_bytes(), "APR-2026-001", false);
        let handoff = prepare_public_handoff(
            &manifest,
            &reg,
            &PatchSubmission {
                patch_bytes: patch.as_bytes(),
                approval_id: Some("APR-2026-001"),
            },
        )
        .expect("valid manifest")
        .expect("clean patch approved");

        assert_eq!(handoff.approval_id(), "APR-2026-001");
        assert_eq!(handoff.core_revision(), PINNED_CORE);
        assert_eq!(handoff.patch_bytes(), patch.as_bytes());
        assert!(handoff.audit_json().contains("\"approved\":true"));
        assert!(handoff.audit_json().contains("\"patch_digest\":\""));
        assert!(
            handoff
                .audit_json()
                .contains("\"approval_id\":\"APR-2026-001\"")
        );
        assert!(handoff.audit_json().contains("\"refusals\":[]"));
    }

    #[test]
    fn planted_negative_fitted_constants_exact_rescaled_scientific_and_rational_refuse_naming_line()
    {
        let manifest = sample_manifest();
        for (label, added_expr) in [
            ("exact percent", "let r = 91.15;"),
            ("rescaled fraction 0.9115", "let r = 0.9115;"),
            ("scientific 9.115e-1", "let r = 9.115e-1_f64;"),
            ("rescaled ppm/k 91_150", "let r = 91_150;"),
            ("reduced fraction 1823 / 2000", "let r = 1823 / 2000;"),
            (
                "suffixed rational 1823_i128 / 2000_i128",
                "let r = 1823_i128 / 2000_i128;",
            ),
            (
                "ExactQty::new(1823, 2000)",
                "let r = ExactQty::new(1823, 2000);",
            ),
            ("trailing zero 0.911500", "let r = 0.911500;"),
        ] {
            let patch = format!(
                "diff --git a/crates/fmine-plant/src/model.rs b/crates/fmine-plant/src/model.rs\n\
                 --- a/crates/fmine-plant/src/model.rs\n\
                 +++ b/crates/fmine-plant/src/model.rs\n\
                 @@ -40,2 +40,3 @@\n \
                 fn demo() {{\n\
                 +    {added_expr}\n \
                 }}\n"
            );
            let reg = register_approval(&manifest, patch.as_bytes(), "APR-2026-002", false);
            let report = audit_overlay_patch(
                &manifest,
                &reg,
                &PatchSubmission {
                    patch_bytes: patch.as_bytes(),
                    approval_id: Some("APR-2026-002"),
                },
            )
            .expect("audit runs");
            assert!(!report.approved, "{label} must be refused");
            let hit = report
                .findings
                .iter()
                .find(|f| matches!(f.kind, TaintFindingKind::FittedConstantLeak { .. }))
                .unwrap_or_else(|| panic!("{label}: expected FittedConstantLeak in {report:?}"));
            assert_eq!(hit.file, "crates/fmine-plant/src/model.rs", "{label}");
            assert_eq!(hit.line, 41, "{label}: exact line number must be reported");
            assert_eq!(hit.refusal.code, RefusalCode::MnpiWall301.as_str());
        }
    }

    #[test]
    fn planted_negative_site_and_person_identifiers_refuse_naming_line() {
        let manifest = sample_manifest();
        for (label, line_body) in [
            (
                "site id snake_case",
                "// calibrated on synth_kestrel_copper",
            ),
            ("multi-word pit name", "let name = \"kestrel pit north\";"),
            (
                "camelCase person name",
                "const REVIEWER: &str = \"AminaBanda\";",
            ),
            ("substring in ident", "fn malundwe_head_grade() {}"),
        ] {
            let patch = format!(
                "diff --git a/crates/fmine-plant/src/lib.rs b/crates/fmine-plant/src/lib.rs\n\
                 --- a/crates/fmine-plant/src/lib.rs\n\
                 +++ b/crates/fmine-plant/src/lib.rs\n\
                 @@ -12,1 +12,2 @@\n \
                 pub fn ok() {{}}\n\
                 +{line_body}\n"
            );
            let reg = register_approval(&manifest, patch.as_bytes(), "APR-2026-003", false);
            let report = audit_overlay_patch(
                &manifest,
                &reg,
                &PatchSubmission {
                    patch_bytes: patch.as_bytes(),
                    approval_id: Some("APR-2026-003"),
                },
            )
            .expect("audit runs");
            assert!(!report.approved, "{label} must be refused");
            let hit = report
                .findings
                .iter()
                .find(|f| matches!(f.kind, TaintFindingKind::DenyIdentifierLeak { .. }))
                .unwrap_or_else(|| panic!("{label}: expected DenyIdentifierLeak"));
            assert_eq!(hit.line, 13, "{label}");
            assert_eq!(hit.refusal.code, RefusalCode::MnpiWall301.as_str());
        }
    }

    #[test]
    fn planted_negative_unprovenanced_csv_and_binary_data_files_refuse_naming_line() {
        let manifest = sample_manifest();
        // (c) CSV fixture with no fmine-gen seed and no public locator + sha256.
        let unseeded_csv = concat!(
            "diff --git a/tests/fixtures/raw_balance.csv b/tests/fixtures/raw_balance.csv\n",
            "--- /dev/null\n",
            "+++ b/tests/fixtures/raw_balance.csv\n",
            "@@ -0,0 +1,2 @@\n",
            "+stream,dry_tonnes,cu_pct\n",
            "+feed,2000000,0.60\n",
        );
        let reg = register_approval(&manifest, unseeded_csv.as_bytes(), "APR-2026-004", false);
        let report = audit_overlay_patch(
            &manifest,
            &reg,
            &PatchSubmission {
                patch_bytes: unseeded_csv.as_bytes(),
                approval_id: Some("APR-2026-004"),
            },
        )
        .expect("audit");
        assert!(!report.approved);
        let hit = report
            .findings
            .iter()
            .find(|f| matches!(f.kind, TaintFindingKind::UnprovenancedFixture { .. }))
            .expect("UnprovenancedFixture");
        assert_eq!(hit.file, "tests/fixtures/raw_balance.csv");
        assert_eq!(hit.line, 1);

        // Forbidden raw workbook file (`.xlsx`).
        let xlsx_patch = concat!(
            "diff --git a/tests/site_export.xlsx b/tests/site_export.xlsx\n",
            "--- /dev/null\n",
            "+++ b/tests/site_export.xlsx\n",
            "Binary files /dev/null and b/tests/site_export.xlsx differ\n",
        );
        let reg2 = register_approval(&manifest, xlsx_patch.as_bytes(), "APR-2026-005", false);
        let report2 = audit_overlay_patch(
            &manifest,
            &reg2,
            &PatchSubmission {
                patch_bytes: xlsx_patch.as_bytes(),
                approval_id: Some("APR-2026-005"),
            },
        )
        .expect("audit");
        assert!(!report2.approved);
        assert!(
            report2
                .findings
                .iter()
                .any(|f| matches!(f.kind, TaintFindingKind::ForbiddenDataFile { .. }))
        );
    }

    #[test]
    fn missing_revoked_or_mismatched_approval_id_always_refuses() {
        let manifest = sample_manifest();
        let patch = concat!(
            "diff --git a/crates/fmine-plant/src/ok.rs b/crates/fmine-plant/src/ok.rs\n",
            "--- a/crates/fmine-plant/src/ok.rs\n",
            "+++ b/crates/fmine-plant/src/ok.rs\n",
            "@@ -1,1 +1,2 @@\n",
            " pub fn ok() {}\n",
            "+pub fn ok2() {}\n",
        );
        let reg = register_approval(&manifest, patch.as_bytes(), "APR-2026-006", false);

        // Missing approval_id -> FMINE-REF-304.
        let r_missing = audit_overlay_patch(
            &manifest,
            &reg,
            &PatchSubmission {
                patch_bytes: patch.as_bytes(),
                approval_id: None,
            },
        )
        .expect("audit");
        assert!(!r_missing.approved);
        assert_eq!(
            r_missing.findings[0].refusal.code,
            RefusalCode::MissingHumanToken304.as_str()
        );

        // Revoked approval_id -> FMINE-REF-304.
        let reg_revoked = register_approval(&manifest, patch.as_bytes(), "APR-2026-REV", true);
        let r_revoked = audit_overlay_patch(
            &manifest,
            &reg_revoked,
            &PatchSubmission {
                patch_bytes: patch.as_bytes(),
                approval_id: Some("APR-2026-REV"),
            },
        )
        .expect("audit");
        assert!(!r_revoked.approved);
        assert!(matches!(
            r_revoked.findings[0].kind,
            TaintFindingKind::RevokedApproval { .. }
        ));

        // Mutated patch bytes after approval -> digest mismatch -> FMINE-REF-304.
        let mutated = format!("{patch}+pub fn extra() {{}}\n");
        let r_tampered = audit_overlay_patch(
            &manifest,
            &reg,
            &PatchSubmission {
                patch_bytes: mutated.as_bytes(),
                approval_id: Some("APR-2026-006"),
            },
        )
        .expect("audit");
        assert!(!r_tampered.approved);
        assert!(matches!(
            r_tampered.findings[0].kind,
            TaintFindingKind::UnknownOrMismatchedApproval { .. }
        ));
    }

    #[test]
    fn overlay_residency_enforces_zambia_dpa_s70_in_country_for_personal_data() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root")
            .to_path_buf();
        let registry =
            ResidencyRegistry::load_from_root(&root).expect("load committed residency registry");
        let manifest = sample_manifest();
        let none = BTreeSet::new();

        // Hosting personal data inside Zambia (ZM -> ZM) is allowed.
        assert!(
            validate_overlay_residency(&manifest, "ZM", DataClass::Personal, &none, &registry)
                .is_ok()
        );
        // Exporting personal data out of Zambia to US without instrument is refused (FMINE-REF-303).
        let err =
            validate_overlay_residency(&manifest, "US", DataClass::Personal, &none, &registry)
                .expect_err("ZM -> US personal data must be refused");
        assert_eq!(err.to_refusal().code, RefusalCode::Residency303.as_str());
    }

    #[test]
    fn fresh_eyes_scanner_hardening_leading_dot_from_ratio_large_int_and_devnull_smuggling() {
        let mut manifest = sample_manifest();
        manifest.fitted_constants.push(OverlayConstant {
            name: "tiny_reagent_rate".to_string(),
            raw_value: "0.0009115".to_string(),
            unit: Some("mass_fraction".to_string()),
        });
        manifest.fitted_constants.push(OverlayConstant {
            name: "scaled_tons_basis".to_string(),
            raw_value: "91150000000000".to_string(),
            unit: Some("t".to_string()),
        });

        // 1. Leading-dot `.0009115`, `from_ratio(1823, 2000)`, and 14/16-digit underscore integer
        //    `91_150_000_000_000_000` (shift +3 from 91150000000000) must all be caught.
        for (label, added_line) in [
            ("leading dot", "const RATE: &str = \".0009115\";"),
            (
                "from_ratio constructor",
                "let q = ExactQty::from_ratio(1823, 2000);",
            ),
            (
                "large underscore int",
                "const N: u128 = 91_150_000_000_000;",
            ),
        ] {
            let patch = format!(
                "diff --git a/crates/fmine-plant/src/x.rs b/crates/fmine-plant/src/x.rs\n\
                 --- a/crates/fmine-plant/src/x.rs\n\
                 +++ b/crates/fmine-plant/src/x.rs\n\
                 @@ -1,1 +1,2 @@\n \
                 pub fn f() {{}}\n\
                 +{added_line}\n"
            );
            let reg = register_approval(&manifest, patch.as_bytes(), "APR-HARDEN-1", false);
            let rep = audit_overlay_patch(
                &manifest,
                &reg,
                &PatchSubmission {
                    patch_bytes: patch.as_bytes(),
                    approval_id: Some("APR-HARDEN-1"),
                },
            )
            .expect("audit");
            assert!(!rep.approved, "{label} must refuse");
            assert!(
                rep.findings.iter().any(|f| f.line == 2
                    && matches!(f.kind, TaintFindingKind::FittedConstantLeak { .. })),
                "{label}: expected line-2 FittedConstantLeak in {rep:?}"
            );
        }

        // 2. Added line smuggled after `+++ /dev/null` must fail closed as MalformedPatch.
        let smuggled = concat!(
            "diff --git a/crates/fmine-plant/src/old.rs b/crates/fmine-plant/src/old.rs\n",
            "--- a/crates/fmine-plant/src/old.rs\n",
            "+++ /dev/null\n",
            "@@ -1,1 +0,0 @@\n",
            "-pub fn gone() {}\n",
            "+const LEAK: &str = \"91.15\";\n",
        );
        let reg_s = register_approval(&manifest, smuggled.as_bytes(), "APR-HARDEN-2", false);
        let rep_s = audit_overlay_patch(
            &manifest,
            &reg_s,
            &PatchSubmission {
                patch_bytes: smuggled.as_bytes(),
                approval_id: Some("APR-HARDEN-2"),
            },
        )
        .expect("audit");
        assert!(!rep_s.approved);
        assert!(
            rep_s
                .findings
                .iter()
                .any(|f| matches!(f.kind, TaintFindingKind::MalformedPatch { .. })),
            "expected MalformedPatch on smuggled +++ /dev/null addition: {rep_s:?}"
        );
    }
}
