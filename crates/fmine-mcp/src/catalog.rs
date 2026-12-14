//! Strict `registries/verbs.toml` parser, MCP tool schema projection, and `<= 7`-tool task
//! clustering (`BD-244`, `PO-ADIT-1`, `PO-ADIT-2`, plan §30.2–§30.4).
//! Determinism: BitwisePortable

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use fmine_core::codec::Encoder;
use fmine_core::hash::{Digest32, blake3_hash, sha256};
use fmine_evidence::{CATALOG, Refusal, RefusalCode};

use crate::json::{JsonValue, to_canonical_json};

/// Maximum tools allowed in any single MCP task cluster (plan §30.3: *"Tools come in clusters of
/// at most 7, each cluster a task, so an agent's tool list stays legible"*).
pub const MAX_CLUSTER_TOOLS: usize = 7;

/// Relative path to the canonical verb registry inside a FrankenMining workspace.
pub const VERBS_REGISTRY_REL_PATH: &str = "registries/verbs.toml";

/// The 18 named subsystems of plan §0.5.
const SUBSYSTEMS: [&str; 18] = [
    "Bedrock",
    "Plumb",
    "Lodestar",
    "Corebox",
    "Strata",
    "Highwall",
    "Pushback",
    "Headframe",
    "Crucible",
    "Freeboard",
    "Muster",
    "Touchstone",
    "Bullion",
    "Hallmark",
    "Helm",
    "Portal",
    "Adit",
    "Testpit",
];

/// One validated `[[verb]]` row from `registries/verbs.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerbRow {
    pub line: usize,
    pub path: String,
    pub subsystem: String,
    pub mutates_authority: bool,
    pub description: String,
}

/// Authority exposure classification for a projected MCP tool (§30.2–§30.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ToolKind {
    /// Read-only cognition-plane query (`mutates_authority = false`).
    Read,
    /// Non-committing preparation draft (`mutates_authority = true`, named `prepare_fmine_*`).
    /// Execution against authority state requires a `HumanAuthorityToken` (`§30.4`, `FMINE-REF-304`).
    Prepare,
}

impl ToolKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Prepare => "prepare",
        }
    }

    #[must_use]
    const fn tag(self) -> u8 {
        match self {
            Self::Read => 1,
            Self::Prepare => 2,
        }
    }
}

/// Session exposure profile for `fmine-mcp`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExposureMode {
    /// Standard MCP surface: read-only tools plus non-committing `prepare_*` drafts (§30.3).
    FullPrepare,
    /// Strict pilot read-only slice (`bd-onu6`): exposes ONLY `ToolKind::Read` tools; zero
    /// `prepare_*` tools are listed or callable (`FMINE-REF-304`).
    ReadOnlyPilot,
}

impl ExposureMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FullPrepare => "full_prepare",
            Self::ReadOnlyPilot => "read_only_pilot",
        }
    }
}

/// Standard MCP tool annotations (`2025-03-26` specification).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct McpToolAnnotations {
    pub read_only_hint: bool,
    pub destructive_hint: bool,
    pub idempotent_hint: bool,
    pub open_world_hint: bool,
}

impl McpToolAnnotations {
    #[must_use]
    pub fn to_json(self) -> JsonValue {
        JsonValue::object([
            ("readOnlyHint", JsonValue::Bool(self.read_only_hint)),
            ("destructiveHint", JsonValue::Bool(self.destructive_hint)),
            ("idempotentHint", JsonValue::Bool(self.idempotent_hint)),
            ("openWorldHint", JsonValue::Bool(self.open_world_hint)),
        ])
    }
}

/// One projected MCP tool mapped 1-to-1 from a `registries/verbs.toml` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpToolSpec {
    pub tool_name: String,
    pub verb_path: String,
    pub subsystem: String,
    pub cluster: String,
    pub kind: ToolKind,
    pub mutates_authority: bool,
    pub requires_human_authority_token: bool,
    pub description: String,
    pub annotations: McpToolAnnotations,
    pub input_schema: JsonValue,
    pub output_schema: JsonValue,
}

impl McpToolSpec {
    /// Render this tool as an MCP `tools/list` entry (`name`, `description`, `inputSchema`,
    /// `outputSchema`, `annotations`).
    #[must_use]
    pub fn to_mcp_tool_json(&self) -> JsonValue {
        JsonValue::object([
            ("name", JsonValue::Str(self.tool_name.clone())),
            ("description", JsonValue::Str(self.description.clone())),
            ("inputSchema", self.input_schema.clone()),
            ("outputSchema", self.output_schema.clone()),
            ("annotations", self.annotations.to_json()),
        ])
    }
}

/// Cohesive task cluster containing `1..=MAX_CLUSTER_TOOLS` (`<= 7`) MCP tools (§30.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpCluster {
    pub name: String,
    pub subsystem: String,
    pub tool_names: Vec<String>,
}

/// Complete projected MCP catalogue derived from `registries/verbs.toml` and `fmine_evidence::CATALOG`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpCatalog {
    pub registry_sha256: [u8; 32],
    pub tools: Vec<McpToolSpec>,
    pub clusters: Vec<McpCluster>,
    pub catalog_digest: Digest32,
}

impl McpCatalog {
    /// Lookup a tool by MCP `tool_name`.
    #[must_use]
    pub fn tool_by_name(&self, name: &str) -> Option<&McpToolSpec> {
        self.tools.iter().find(|t| t.tool_name == name)
    }

    /// Lookup a cluster by name.
    #[must_use]
    pub fn cluster_by_name(&self, name: &str) -> Option<&McpCluster> {
        self.clusters.iter().find(|c| c.name == name)
    }

    /// Return tools visible under `(mode, cluster_filter)`.
    ///
    /// Refuses unknown cluster names in `cluster_filter` (`FMINE-REF-109`).
    pub fn visible_tools(
        &self,
        mode: ExposureMode,
        cluster_filter: Option<&BTreeSet<String>>,
    ) -> Result<Vec<&McpToolSpec>, Refusal> {
        if let Some(wanted) = cluster_filter {
            for cname in wanted {
                if self.cluster_by_name(cname).is_none() {
                    return Err(Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        format!("unknown MCP cluster {cname:?}"),
                    ));
                }
            }
        }
        let mut out = Vec::new();
        for tool in &self.tools {
            if mode == ExposureMode::ReadOnlyPilot && tool.kind != ToolKind::Read {
                continue;
            }
            if let Some(wanted) = cluster_filter
                && !wanted.contains(&tool.cluster)
            {
                continue;
            }
            out.push(tool);
        }
        Ok(out)
    }

    /// Project a strictly read-only pilot view (`bd-onu6`), dropping every `ToolKind::Prepare` tool
    /// and every empty cluster while preserving the `<= 7` cluster cap.
    #[must_use]
    pub fn read_only_view(&self) -> Self {
        let tools: Vec<McpToolSpec> = self
            .tools
            .iter()
            .filter(|t| t.kind == ToolKind::Read)
            .cloned()
            .collect();
        let ro_names: BTreeSet<&str> = tools.iter().map(|t| t.tool_name.as_str()).collect();
        let mut clusters = Vec::new();
        for c in &self.clusters {
            let kept: Vec<String> = c
                .tool_names
                .iter()
                .filter(|n| ro_names.contains(n.as_str()))
                .cloned()
                .collect();
            if !kept.is_empty() {
                clusters.push(McpCluster {
                    name: c.name.clone(),
                    subsystem: c.subsystem.clone(),
                    tool_names: kept,
                });
            }
        }
        let catalog_digest = compute_catalog_digest(&self.registry_sha256, &tools, &clusters);
        Self {
            registry_sha256: self.registry_sha256,
            tools,
            clusters,
            catalog_digest,
        }
    }
}

// ---------------------------------------------------------------------------
// Strict `registries/verbs.toml` parser (mirrors xtask/src/verbs.rs)
// ---------------------------------------------------------------------------

fn reg_err(detail: impl Into<String>) -> Refusal {
    Refusal::new(
        RefusalCode::OutsidePhysicalDomain109,
        format!("verbs registry: {}", detail.into()),
    )
}

fn only_comment(tail: &str) -> Result<(), String> {
    let t = tail.trim_start();
    if t.is_empty() || t.starts_with('#') {
        Ok(())
    } else {
        Err(format!("unexpected trailing text {t:?}"))
    }
}

fn parse_basic_string(raw: &str) -> Result<String, String> {
    let Some(body) = raw.strip_prefix('"') else {
        return Err(format!("expected basic quoted string, got {raw:?}"));
    };
    if raw.starts_with("\"\"\"") {
        return Err("multi-line strings are outside the verbs registry schema".to_string());
    }
    let mut out = String::new();
    let mut chars = body.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => {
                only_comment(&body[i + 1..])?;
                return Ok(out);
            }
            '\\' => match chars.next() {
                Some((_, '"')) => out.push('"'),
                Some((_, '\\')) => out.push('\\'),
                Some((_, other)) => {
                    return Err(format!(
                        "escape \\{other} is outside the verbs registry schema (only \\\" and \\\\)"
                    ));
                }
                None => return Err("unterminated string".to_string()),
            },
            c if (c as u32) < 0x20 => {
                return Err(format!("control character U+{:04X} in string", c as u32));
            }
            c => out.push(c),
        }
    }
    Err("unterminated string".to_string())
}

fn parse_bool(raw: &str) -> Result<bool, String> {
    let (token, tail) = match raw.find(|c: char| c.is_whitespace() || c == '#') {
        Some(i) => (&raw[..i], &raw[i..]),
        None => (raw, ""),
    };
    let val = match token {
        "true" => true,
        "false" => false,
        other => return Err(format!("expected boolean true|false, got {other:?}")),
    };
    only_comment(tail)?;
    Ok(val)
}

fn is_valid_verb_path(path: &str) -> bool {
    !path.is_empty()
        && path.trim() == path
        && !path.contains("  ")
        && path
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b' ' || b == b'-')
        && path
            .split(' ')
            .all(|seg| !seg.is_empty() && !seg.starts_with('-') && !seg.ends_with('-'))
}

#[derive(Default)]
struct PendingRow {
    line: usize,
    seen: BTreeSet<String>,
    path: Option<String>,
    subsystem: Option<String>,
    mutates_authority: Option<bool>,
    description: Option<String>,
}

impl PendingRow {
    fn finish(self, seen_paths: &mut BTreeSet<String>) -> Result<VerbRow, Refusal> {
        let line = self.line;
        let path = self
            .path
            .ok_or_else(|| reg_err(format!("line {line}: [[verb]] lacks path")))?;
        if !is_valid_verb_path(&path) {
            return Err(reg_err(format!("line {line}: invalid verb path {path:?}")));
        }
        if !seen_paths.insert(path.clone()) {
            return Err(reg_err(format!(
                "line {line}: duplicate verb path {path:?}"
            )));
        }
        let subsystem = self
            .subsystem
            .ok_or_else(|| reg_err(format!("line {line}: [[verb]] lacks subsystem")))?;
        if !SUBSYSTEMS.contains(&subsystem.as_str()) {
            return Err(reg_err(format!(
                "line {line}: unknown subsystem {subsystem:?}"
            )));
        }
        let mutates_authority = self
            .mutates_authority
            .ok_or_else(|| reg_err(format!("line {line}: [[verb]] lacks mutates_authority")))?;
        let description = self
            .description
            .ok_or_else(|| reg_err(format!("line {line}: [[verb]] lacks description")))?;
        if description.is_empty() || description.trim() != description {
            return Err(reg_err(format!(
                "line {line}: description is empty or has surrounding whitespace"
            )));
        }
        Ok(VerbRow {
            line,
            path,
            subsystem,
            mutates_authority,
            description,
        })
    }
}

/// Parse `registries/verbs.toml` (schema version 1) with strict fail-closed validation.
pub fn parse_verbs_registry(text: &str) -> Result<Vec<VerbRow>, Refusal> {
    let mut saw_schema_version = false;
    let mut rows = Vec::new();
    let mut seen_paths = BTreeSet::new();
    let mut pending: Option<PendingRow> = None;

    for (idx, raw) in text.lines().enumerate() {
        let line = idx + 1;
        let s = raw.trim();
        if s.is_empty() || s.starts_with('#') {
            continue;
        }
        if let Some(rest) = s.strip_prefix("[[") {
            let Some((table, tail)) = rest.split_once("]]") else {
                return Err(reg_err(format!("line {line}: unterminated `[[` header")));
            };
            only_comment(tail).map_err(|e| reg_err(format!("line {line}: {e}")))?;
            let table = table.trim();
            if table != "verb" {
                return Err(reg_err(format!("line {line}: unknown table [[{table}]]")));
            }
            if !saw_schema_version {
                return Err(reg_err(format!(
                    "line {line}: schema_version = 1 must appear before the first [[verb]]"
                )));
            }
            if let Some(prev) = pending.take() {
                rows.push(prev.finish(&mut seen_paths)?);
            }
            pending = Some(PendingRow {
                line,
                ..PendingRow::default()
            });
            continue;
        }
        if s.starts_with('[') {
            return Err(reg_err(format!(
                "line {line}: plain [table] headers are outside the schema"
            )));
        }
        let Some((k, v)) = s.split_once('=') else {
            return Err(reg_err(format!("line {line}: expected `key = value`")));
        };
        let key = k.trim();
        let val = v.trim();
        match pending.as_mut() {
            None => {
                if key != "schema_version" || saw_schema_version {
                    return Err(reg_err(format!(
                        "line {line}: unexpected or duplicate top-level key {key:?}"
                    )));
                }
                let (token, tail) = match val.find(|c: char| c.is_whitespace() || c == '#') {
                    Some(i) => (&val[..i], &val[i..]),
                    None => (val, ""),
                };
                if token != "1" {
                    return Err(reg_err(format!(
                        "line {line}: unsupported schema_version {token:?} (expected 1)"
                    )));
                }
                only_comment(tail).map_err(|e| reg_err(format!("line {line}: {e}")))?;
                saw_schema_version = true;
            }
            Some(row) => {
                if !row.seen.insert(key.to_string()) {
                    return Err(reg_err(format!("line {line}: duplicate key {key:?}")));
                }
                match key {
                    "path" => {
                        row.path = Some(
                            parse_basic_string(val)
                                .map_err(|e| reg_err(format!("line {line}: {e}")))?,
                        );
                    }
                    "subsystem" => {
                        row.subsystem = Some(
                            parse_basic_string(val)
                                .map_err(|e| reg_err(format!("line {line}: {e}")))?,
                        );
                    }
                    "mutates_authority" => {
                        row.mutates_authority = Some(
                            parse_bool(val).map_err(|e| reg_err(format!("line {line}: {e}")))?,
                        );
                    }
                    "description" => {
                        row.description = Some(
                            parse_basic_string(val)
                                .map_err(|e| reg_err(format!("line {line}: {e}")))?,
                        );
                    }
                    other => {
                        return Err(reg_err(format!("line {line}: unknown field {other:?}")));
                    }
                }
            }
        }
    }
    if let Some(last) = pending {
        rows.push(last.finish(&mut seen_paths)?);
    }
    if !saw_schema_version || rows.is_empty() {
        return Err(reg_err(
            "verbs registry requires schema_version = 1 and at least one [[verb]] row",
        ));
    }
    Ok(rows)
}

// ---------------------------------------------------------------------------
// Deterministic MCP tool naming, JSON schemas, and `<= 7` semantic clustering
// ---------------------------------------------------------------------------

/// Canonical MCP tool name for a registered verb row (§30.3–§30.4).
///
/// - Read-only verbs (`mutates_authority = false`): `fmine_<slug>`.
/// - Authority-affecting verbs (`mutates_authority = true`): `prepare_fmine_<slug>`.
#[must_use]
pub fn canonical_tool_name(verb_path: &str, mutates_authority: bool) -> String {
    let slug: String = verb_path
        .chars()
        .map(|c| if c == ' ' || c == '-' { '_' } else { c })
        .collect();
    if mutates_authority {
        format!("prepare_fmine_{slug}")
    } else {
        format!("fmine_{slug}")
    }
}

/// Semantic base task cluster for a verb row before deterministic `<= 7` overflow partitioning.
fn base_cluster_for_verb(row: &VerbRow) -> String {
    let p = row.path.as_str();
    match row.subsystem.as_str() {
        "Adit" => {
            if p.starts_with("reliance ") {
                if row.mutates_authority {
                    "adit_reliance_prepare".to_string()
                } else {
                    "adit_reliance_read".to_string()
                }
            } else {
                "adit_ops".to_string()
            }
        }
        "Bullion" => {
            if p.starts_with("metrics ") || p == "compare" || p == "mirror" {
                "bullion_metrics".to_string()
            } else {
                "bullion_assurance".to_string()
            }
        }
        "Corebox" => {
            if matches!(
                p,
                "drill qaqc"
                    | "drill blanks"
                    | "drill duplicates"
                    | "drill umpire"
                    | "drill monitor"
            ) {
                "corebox_drill_qaqc".to_string()
            } else {
                "corebox_drill_geometry".to_string()
            }
        }
        "Crucible" => {
            if matches!(
                p,
                "recovery gap"
                    | "plant recovery"
                    | "plant recovery-audit"
                    | "plant rtd"
                    | "plant rtd-infer"
            ) {
                "crucible_recovery".to_string()
            } else if matches!(
                p,
                "plant balance"
                    | "plant reconcile"
                    | "plant reconcile-raw"
                    | "plant flowsheet"
                    | "plant transfer"
                    | "plant met-import"
            ) {
                "crucible_balance".to_string()
            } else {
                "crucible_production".to_string()
            }
        }
        "Helm" => {
            if p.starts_with("decide journal ") {
                "helm_journal".to_string()
            } else if matches!(
                p,
                "decide recovery-bounds"
                    | "decide coverage-bounds"
                    | "decide scheme"
                    | "check developer-npv"
            ) {
                "helm_bounds".to_string()
            } else {
                "helm_decisions".to_string()
            }
        }
        "Lodestar" => "lodestar_screen".to_string(),
        "Plumb" => {
            if p.starts_with("forecast journal ") {
                let sub = p.strip_prefix("forecast journal ").unwrap_or(p);
                if matches!(
                    sub,
                    "init"
                        | "register"
                        | "register-assumption"
                        | "resolve-assumption"
                        | "freeze"
                        | "outcome"
                        | "resolve"
                ) {
                    "plumb_forecast_journal_lifecycle".to_string()
                } else if matches!(
                    sub,
                    "restate"
                        | "assess"
                        | "inspect"
                        | "report"
                        | "compare"
                        | "correction"
                        | "register-correction"
                ) {
                    "plumb_forecast_journal_review".to_string()
                } else {
                    "plumb_forecast_journal_ops".to_string()
                }
            } else if p.starts_with("forecast ") {
                "plumb_forecast_records".to_string()
            } else {
                "plumb_claims".to_string()
            }
        }
        "Portal" => "portal_lint".to_string(),
        "Pushback" => "pushback_plan".to_string(),
        "Touchstone" => "touchstone_recon".to_string(),
        other => {
            let sub_low = other.to_ascii_lowercase();
            let first = p.split(' ').next().unwrap_or("ops").replace('-', "_");
            format!("{sub_low}_{first}")
        }
    }
}

/// Build the Draft 2020-12 `inputSchema` for a projected MCP tool.
#[must_use]
pub fn build_tool_input_schema(row: &VerbRow) -> JsonValue {
    let mut props = BTreeMap::new();
    let args_description = if row.path == "doctor" {
        "Ordered doctor flags: --segment <file-or-chain-directory> and --obligations <file-or-chain-directory> may repeat; --emit-clearance <new-path> requires authority chain directories and exactly one obligation chain directory. It creates a standalone diagnostic receipt only after locked verification and zero unresolved obligations; it never authorizes recovery or changes authority. No shell interpolation; --workspace/--json/--format are managed by fmine-mcp".to_string()
    } else {
        format!(
            "Ordered CLI flags/arguments appended after `fmine {}` (no shell interpolation; --workspace/--json/--format are managed by fmine-mcp)",
            row.path
        )
    };
    props.insert(
        "args".to_string(),
        JsonValue::object([
            ("type", JsonValue::Str("array".to_string())),
            (
                "items",
                JsonValue::object([("type", JsonValue::Str("string".to_string()))]),
            ),
            ("description", JsonValue::Str(args_description)),
        ]),
    );
    let mut required = Vec::new();
    if row.mutates_authority {
        props.insert(
            "idempotency_key".to_string(),
            JsonValue::object([
                ("type", JsonValue::Str("string".to_string())),
                ("minLength", JsonValue::Int(1)),
                (
                    "description",
                    JsonValue::Str(
                        "Mandatory caller-supplied idempotency key for preparing a human-review draft (§30.2, §30.4)"
                            .to_string(),
                    ),
                ),
            ]),
        );
        props.insert(
            "rationale".to_string(),
            JsonValue::object([
                ("type", JsonValue::Str("string".to_string())),
                (
                    "description",
                    JsonValue::Str(
                        "Optional rationale recorded on the AgentUpload REVIEW_REQUIRED draft"
                            .to_string(),
                    ),
                ),
            ]),
        );
        required.push(JsonValue::Str("idempotency_key".to_string()));
    }
    JsonValue::object([
        (
            "$schema",
            JsonValue::Str("https://json-schema.org/draft/2020-12/schema".to_string()),
        ),
        ("type", JsonValue::Str("object".to_string())),
        ("additionalProperties", JsonValue::Bool(false)),
        ("required", JsonValue::Array(required)),
        ("properties", JsonValue::Object(props)),
    ])
}

/// Build the Draft 2020-12 `outputSchema` pinned to `INV-002` (`const: false`) and the live
/// compiled `fmine_evidence::CATALOG` refusal codes (`PO-ADIT-1`, `PO-ADIT-2`).
#[must_use]
pub fn build_tool_output_schema(mutates_authority: bool) -> JsonValue {
    let refusal_enum: Vec<JsonValue> = CATALOG
        .iter()
        .map(|spec| JsonValue::Str(spec.code.to_string()))
        .collect();

    let refusal_schema = JsonValue::object([
        ("type", JsonValue::Str("object".to_string())),
        ("additionalProperties", JsonValue::Bool(false)),
        (
            "required",
            JsonValue::Array(vec![
                JsonValue::Str("code".to_string()),
                JsonValue::Str("exit_code".to_string()),
                JsonValue::Str("what".to_string()),
                JsonValue::Str("fix".to_string()),
            ]),
        ),
        (
            "properties",
            JsonValue::object([
                (
                    "code",
                    JsonValue::object([
                        ("type", JsonValue::Str("string".to_string())),
                        ("enum", JsonValue::Array(refusal_enum)),
                    ]),
                ),
                (
                    "exit_code",
                    JsonValue::object([
                        ("type", JsonValue::Str("integer".to_string())),
                        ("minimum", JsonValue::Int(1)),
                        ("maximum", JsonValue::Int(9)),
                    ]),
                ),
                (
                    "what",
                    JsonValue::object([
                        ("type", JsonValue::Str("string".to_string())),
                        ("minLength", JsonValue::Int(1)),
                    ]),
                ),
                (
                    "fix",
                    JsonValue::object([
                        ("type", JsonValue::Str("string".to_string())),
                        ("minLength", JsonValue::Int(1)),
                    ]),
                ),
            ]),
        ),
    ]);

    let inv002_flags_schema = JsonValue::object([
        ("type", JsonValue::Str("object".to_string())),
        ("additionalProperties", JsonValue::Bool(false)),
        (
            "required",
            JsonValue::Array(vec![
                JsonValue::Str("reserve_disclosure_claim".to_string()),
                JsonValue::Str("execution_authorized".to_string()),
                JsonValue::Str("geotechnical_signoff".to_string()),
                JsonValue::Str("regulatory_compliance_claim".to_string()),
            ]),
        ),
        (
            "properties",
            JsonValue::object([
                (
                    "reserve_disclosure_claim",
                    JsonValue::object([("const", JsonValue::Bool(false))]),
                ),
                (
                    "execution_authorized",
                    JsonValue::object([("const", JsonValue::Bool(false))]),
                ),
                (
                    "geotechnical_signoff",
                    JsonValue::object([("const", JsonValue::Bool(false))]),
                ),
                (
                    "regulatory_compliance_claim",
                    JsonValue::object([("const", JsonValue::Bool(false))]),
                ),
            ]),
        ),
    ]);

    let schema_const = if mutates_authority {
        "fmine.mcp.prepare.v1"
    } else {
        "fmine.env.v1"
    };

    let mut props = BTreeMap::new();
    props.insert(
        "schema_version".to_string(),
        JsonValue::object([("const", JsonValue::Str(schema_const.to_string()))]),
    );
    props.insert(
        "verb".to_string(),
        JsonValue::object([
            ("type", JsonValue::Str("string".to_string())),
            ("minLength", JsonValue::Int(1)),
        ]),
    );
    let status_enum = if mutates_authority {
        vec![
            JsonValue::Str("prepared".to_string()),
            JsonValue::Str("refused".to_string()),
        ]
    } else {
        vec![
            JsonValue::Str("ok".to_string()),
            JsonValue::Str("refused".to_string()),
            JsonValue::Str("usage_error".to_string()),
        ]
    };
    props.insert(
        "status".to_string(),
        JsonValue::object([
            ("type", JsonValue::Str("string".to_string())),
            ("enum", JsonValue::Array(status_enum)),
        ]),
    );
    props.insert("flags".to_string(), inv002_flags_schema);
    props.insert(
        "refusal".to_string(),
        JsonValue::object([(
            "oneOf",
            JsonValue::Array(vec![
                JsonValue::object([("type", JsonValue::Str("null".to_string()))]),
                refusal_schema,
            ]),
        )]),
    );
    if mutates_authority {
        props.insert(
            "requires_human_authority_token".to_string(),
            JsonValue::object([("const", JsonValue::Bool(true))]),
        );
    }

    let mut required = vec![
        JsonValue::Str("schema_version".to_string()),
        JsonValue::Str("verb".to_string()),
        JsonValue::Str("status".to_string()),
        JsonValue::Str("flags".to_string()),
        JsonValue::Str("refusal".to_string()),
    ];
    if mutates_authority {
        required.push(JsonValue::Str("requires_human_authority_token".to_string()));
    }

    JsonValue::object([
        (
            "$schema",
            JsonValue::Str("https://json-schema.org/draft/2020-12/schema".to_string()),
        ),
        ("type", JsonValue::Str("object".to_string())),
        ("required", JsonValue::Array(required)),
        ("properties", JsonValue::Object(props)),
    ])
}

/// Project validated [`VerbRow`]s into a clustered [`McpCatalog`] enforcing `<= 7` tools per cluster.
pub fn project_mcp_catalog(registry_bytes: &[u8], rows: &[VerbRow]) -> Result<McpCatalog, Refusal> {
    if rows.is_empty() {
        return Err(reg_err("cannot project empty verb registry"));
    }
    let registry_sha256 = sha256(registry_bytes).0;

    // Group verbs by (subsystem, semantic base cluster) in deterministic BTreeMap order, then
    // split any group exceeding MAX_CLUSTER_TOOLS (7) into balanced sequential parts. Keying by
    // subsystem as well prevents two distinct subsystems from ever merging into one cluster.
    let mut grouped: BTreeMap<(String, String), Vec<&VerbRow>> = BTreeMap::new();
    for row in rows {
        let base = base_cluster_for_verb(row);
        grouped
            .entry((row.subsystem.clone(), base))
            .or_default()
            .push(row);
    }

    let mut clusters: Vec<McpCluster> = Vec::new();
    let mut tool_cluster_map: BTreeMap<String, String> = BTreeMap::new();
    let mut seen_cluster_names: BTreeSet<String> = BTreeSet::new();

    for ((subsystem, base_name), group_rows) in grouped {
        let n_chunks = group_rows.len().div_ceil(MAX_CLUSTER_TOOLS);
        for (chunk_idx, chunk) in group_rows.chunks(MAX_CLUSTER_TOOLS).enumerate() {
            let mut cname = if n_chunks == 1 {
                base_name.clone()
            } else {
                format!("{base_name}_{}", chunk_idx + 1)
            };
            while !seen_cluster_names.insert(cname.clone()) {
                cname.push_str("_x");
            }
            let mut tool_names = Vec::with_capacity(chunk.len());
            for row in chunk {
                let tname = canonical_tool_name(&row.path, row.mutates_authority);
                tool_cluster_map.insert(row.path.clone(), cname.clone());
                tool_names.push(tname);
            }
            clusters.push(McpCluster {
                name: cname,
                subsystem: subsystem.clone(),
                tool_names,
            });
        }
    }

    // Build full McpToolSpec list in canonical registry order.
    let mut tools = Vec::with_capacity(rows.len());
    let mut seen_tool_names = BTreeSet::new();
    for row in rows {
        let tool_name = canonical_tool_name(&row.path, row.mutates_authority);
        if !seen_tool_names.insert(tool_name.clone()) {
            return Err(reg_err(format!(
                "MCP tool name collision on {tool_name:?} (verb {:?})",
                row.path
            )));
        }
        let cluster = tool_cluster_map
            .get(&row.path)
            .cloned()
            .ok_or_else(|| reg_err(format!("verb {:?} missing cluster assignment", row.path)))?;
        let kind = if row.mutates_authority {
            ToolKind::Prepare
        } else {
            ToolKind::Read
        };
        let annotations = McpToolAnnotations {
            read_only_hint: !row.mutates_authority,
            destructive_hint: false,
            idempotent_hint: !row.mutates_authority,
            open_world_hint: false,
        };
        tools.push(McpToolSpec {
            tool_name,
            verb_path: row.path.clone(),
            subsystem: row.subsystem.clone(),
            cluster,
            kind,
            mutates_authority: row.mutates_authority,
            requires_human_authority_token: row.mutates_authority,
            description: row.description.clone(),
            annotations,
            input_schema: build_tool_input_schema(row),
            output_schema: build_tool_output_schema(row.mutates_authority),
        });
    }

    let catalog_digest = compute_catalog_digest(&registry_sha256, &tools, &clusters);
    Ok(McpCatalog {
        registry_sha256,
        tools,
        clusters,
        catalog_digest,
    })
}

fn compute_catalog_digest(
    registry_sha256: &[u8; 32],
    tools: &[McpToolSpec],
    clusters: &[McpCluster],
) -> Digest32 {
    let mut enc = Encoder::new_frame(*b"MCPC", 1);
    enc.put_fixed(registry_sha256);
    enc.put_u64(tools.len() as u64);
    for t in tools {
        enc.put_str(&t.tool_name);
        enc.put_str(&t.verb_path);
        enc.put_str(&t.subsystem);
        enc.put_str(&t.cluster);
        enc.put_u8(t.kind.tag());
        enc.put_u8(u8::from(t.mutates_authority));
        enc.put_u8(u8::from(t.requires_human_authority_token));
        enc.put_str(&t.description);
        enc.put_str(&to_canonical_json(&t.input_schema));
        enc.put_str(&to_canonical_json(&t.output_schema));
    }
    enc.put_u64(clusters.len() as u64);
    for c in clusters {
        enc.put_str(&c.name);
        enc.put_str(&c.subsystem);
        enc.put_u64(c.tool_names.len() as u64);
        for n in &c.tool_names {
            enc.put_str(n);
        }
    }
    blake3_hash(&enc.finish())
}

/// Load and project `<workspace_root>/registries/verbs.toml` into an [`McpCatalog`].
pub fn load_workspace_mcp_catalog(workspace_root: &Path) -> Result<McpCatalog, Refusal> {
    let path = workspace_root.join(VERBS_REGISTRY_REL_PATH);
    let text = fs::read_to_string(&path).map_err(|e| {
        Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("failed to read {}: {e}", path.display()),
        )
    })?;
    let rows = parse_verbs_registry(&text)?;
    project_mcp_catalog(text.as_bytes(), &rows)
}
