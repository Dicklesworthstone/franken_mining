//! `INT-FMCP-001` & `PO-ADIT-1` / `PO-ADIT-2` parity gate diffing projected MCP tool clusters,
//! schemas, authority hints, `INV-002` flags, and refusal enums against `registries/verbs.toml`
//! and `fmine_evidence::CATALOG` (`BD-244`, plan §30.3, §30.6).
//! Determinism: BitwisePortable

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use fmine_core::codec::Encoder;
use fmine_core::hash::{Digest32, blake3_hash, sha256};
use fmine_evidence::{CATALOG, Refusal, RefusalCode};

use crate::catalog::{
    MAX_CLUSTER_TOOLS, McpCatalog, ToolKind, VERBS_REGISTRY_REL_PATH, VerbRow, canonical_tool_name,
    parse_verbs_registry, project_mcp_catalog,
};
use crate::json::JsonValue;

/// Required `INV-002` safety flags that MUST be pinned `{"const": false}` in every MCP tool schema.
pub const INV002_FLAG_NAMES: [&str; 4] = [
    "reserve_disclosure_claim",
    "execution_authorized",
    "geotechnical_signoff",
    "regulatory_compliance_claim",
];

/// Single structured parity failure recorded by [`verify_mcp_parity`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParityViolation {
    pub rule: String,
    pub subject: String,
    pub detail: String,
}

/// Complete `INT-FMCP-001` parity gate report (`PO-ADIT-1`, `PO-ADIT-2`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParityReport {
    pub registry_sha256: [u8; 32],
    pub verb_count: usize,
    pub tool_count: usize,
    pub cluster_count: usize,
    pub max_cluster_size: usize,
    pub read_only_tool_count: usize,
    pub prepare_tool_count: usize,
    pub refusal_code_count: usize,
    pub violations: Vec<ParityViolation>,
    pub passed: bool,
    pub parity_digest: Digest32,
}

impl ParityReport {
    /// Fail closed with `FMINE-REF-207` whenever any parity violation is present.
    pub fn require_passed(&self) -> Result<(), Refusal> {
        if self.passed && self.violations.is_empty() {
            return Ok(());
        }
        let summary = self
            .violations
            .iter()
            .take(5)
            .map(|v| format!("[{}] {}: {}", v.rule, v.subject, v.detail))
            .collect::<Vec<_>>()
            .join("; ");
        Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            format!(
                "INT-FMCP-001 parity gate failed with {} violation(s): {summary}",
                self.violations.len()
            ),
        ))
    }

    /// Canonical one-line JSON summary suitable for CI and `fmine-mcp --check-parity`.
    #[must_use]
    pub fn to_json(&self) -> JsonValue {
        let viols: Vec<JsonValue> = self
            .violations
            .iter()
            .map(|v| {
                JsonValue::object([
                    ("rule", JsonValue::Str(v.rule.clone())),
                    ("subject", JsonValue::Str(v.subject.clone())),
                    ("detail", JsonValue::Str(v.detail.clone())),
                ])
            })
            .collect();
        JsonValue::object([
            ("gate", JsonValue::Str("INT-FMCP-001".to_string())),
            ("passed", JsonValue::Bool(self.passed)),
            ("verb_count", JsonValue::Int(self.verb_count as i64)),
            ("tool_count", JsonValue::Int(self.tool_count as i64)),
            ("cluster_count", JsonValue::Int(self.cluster_count as i64)),
            (
                "max_cluster_size",
                JsonValue::Int(self.max_cluster_size as i64),
            ),
            (
                "read_only_tool_count",
                JsonValue::Int(self.read_only_tool_count as i64),
            ),
            (
                "prepare_tool_count",
                JsonValue::Int(self.prepare_tool_count as i64),
            ),
            (
                "refusal_code_count",
                JsonValue::Int(self.refusal_code_count as i64),
            ),
            ("parity_digest", JsonValue::Str(self.parity_digest.to_hex())),
            ("violations", JsonValue::Array(viols)),
        ])
    }
}

fn push_violation(
    out: &mut Vec<ParityViolation>,
    rule: &str,
    subject: impl Into<String>,
    detail: impl Into<String>,
) {
    out.push(ParityViolation {
        rule: rule.to_string(),
        subject: subject.into(),
        detail: detail.into(),
    });
}

fn extract_refusal_code_enum(output_schema: &JsonValue) -> Option<BTreeSet<String>> {
    let one_of = output_schema
        .get("properties")?
        .get("refusal")?
        .get("oneOf")?
        .as_array()?;
    for branch in one_of {
        if let Some(arr) = branch
            .get("properties")
            .and_then(|p| p.get("code"))
            .and_then(|c| c.get("enum"))
            .and_then(JsonValue::as_array)
        {
            let mut set = BTreeSet::new();
            for item in arr {
                let s = item.as_str()?;
                set.insert(s.to_string());
            }
            return Some(set);
        }
    }
    None
}

fn check_inv002_pinned_false(output_schema: &JsonValue) -> Vec<&'static str> {
    let mut bad = Vec::new();
    let flag_props = output_schema
        .get("properties")
        .and_then(|p| p.get("flags"))
        .and_then(|f| f.get("properties"));
    for &flag in &INV002_FLAG_NAMES {
        let pinned_false = flag_props
            .and_then(|p| p.get(flag))
            .and_then(|v| v.get("const"))
            .and_then(JsonValue::as_bool)
            == Some(false);
        if !pinned_false {
            bad.push(flag);
        }
    }
    bad
}

/// Run the full `INT-FMCP-001` / `PO-ADIT-1` / `PO-ADIT-2` parity gate against a parsed verb list,
/// a candidate [`McpCatalog`], and the expected refusal code list (normally `fmine_evidence::CATALOG`).
#[must_use]
pub fn verify_mcp_parity(
    registry_bytes: &[u8],
    registry_verbs: &[VerbRow],
    catalog: &McpCatalog,
    expected_refusal_codes: &[&str],
) -> ParityReport {
    let registry_sha256 = sha256(registry_bytes).0;
    let mut violations = Vec::new();

    if catalog.registry_sha256 != registry_sha256 {
        push_violation(
            &mut violations,
            "PO-ADIT-2",
            "registry_sha256",
            "catalog registry_sha256 does not match live registries/verbs.toml bytes",
        );
    }

    let reg_by_path: BTreeMap<&str, &VerbRow> = registry_verbs
        .iter()
        .map(|r| (r.path.as_str(), r))
        .collect();
    let expected_refusals: BTreeSet<String> = expected_refusal_codes
        .iter()
        .map(|s| (*s).to_string())
        .collect();

    // 1. Check tool uniqueness, exact bijection with verbs.toml, naming, authority, INV-002, and refusals.
    let mut seen_tool_names = BTreeSet::new();
    let mut seen_verb_paths = BTreeSet::new();
    let mut read_only_count = 0usize;
    let mut prepare_count = 0usize;

    for tool in &catalog.tools {
        if !seen_tool_names.insert(tool.tool_name.as_str()) {
            push_violation(
                &mut violations,
                "PO-ADIT-2",
                &tool.tool_name,
                "duplicate MCP tool name",
            );
        }
        if !seen_verb_paths.insert(tool.verb_path.as_str()) {
            push_violation(
                &mut violations,
                "PO-ADIT-2",
                &tool.verb_path,
                "verb projected to multiple MCP tools",
            );
        }
        match tool.kind {
            ToolKind::Read => read_only_count += 1,
            ToolKind::Prepare => prepare_count += 1,
        }

        match reg_by_path.get(tool.verb_path.as_str()) {
            None => {
                push_violation(
                    &mut violations,
                    "PO-ADIT-2",
                    &tool.tool_name,
                    format!(
                        "ghost MCP tool references unregistered verb {:?}",
                        tool.verb_path
                    ),
                );
            }
            Some(row) => {
                let want_name = canonical_tool_name(&row.path, row.mutates_authority);
                if tool.tool_name != want_name {
                    push_violation(
                        &mut violations,
                        "INT-FMCP-001",
                        &tool.tool_name,
                        format!("expected canonical MCP tool name {want_name:?}"),
                    );
                }
                if tool.subsystem != row.subsystem {
                    push_violation(
                        &mut violations,
                        "PO-ADIT-2",
                        &tool.tool_name,
                        format!(
                            "subsystem {:?} != registry {:?}",
                            tool.subsystem, row.subsystem
                        ),
                    );
                }
                if tool.description != row.description {
                    push_violation(
                        &mut violations,
                        "PO-ADIT-2",
                        &tool.tool_name,
                        "tool description drifted from registries/verbs.toml",
                    );
                }
                if tool.mutates_authority != row.mutates_authority {
                    push_violation(
                        &mut violations,
                        "INT-FMCP-001",
                        &tool.tool_name,
                        "mutates_authority flag disagrees with registries/verbs.toml",
                    );
                }
                if row.mutates_authority {
                    if !tool.tool_name.starts_with("prepare_fmine_")
                        || tool.kind != ToolKind::Prepare
                        || !tool.requires_human_authority_token
                        || tool.annotations.read_only_hint
                    {
                        push_violation(
                            &mut violations,
                            "INT-FMCP-001",
                            &tool.tool_name,
                            "mutates_authority=true verb must map strictly to prepare_fmine_* with requires_human_authority_token=true and readOnlyHint=false (§30.3-30.4)",
                        );
                    }
                    let req_idem = tool
                        .input_schema
                        .get("required")
                        .and_then(JsonValue::as_array)
                        .is_some_and(|arr| {
                            arr.iter().any(|v| v.as_str() == Some("idempotency_key"))
                        });
                    if !req_idem {
                        push_violation(
                            &mut violations,
                            "INT-FMCP-001",
                            &tool.tool_name,
                            "prepare_* tool inputSchema must require idempotency_key (§30.2)",
                        );
                    }
                    let req_human_const = tool
                        .output_schema
                        .get("properties")
                        .and_then(|p| p.get("requires_human_authority_token"))
                        .and_then(|v| v.get("const"))
                        .and_then(JsonValue::as_bool);
                    if req_human_const != Some(true) {
                        push_violation(
                            &mut violations,
                            "INT-FMCP-001",
                            &tool.tool_name,
                            "prepare_* outputSchema must pin requires_human_authority_token const:true",
                        );
                    }
                } else if !tool.tool_name.starts_with("fmine_")
                    || tool.kind != ToolKind::Read
                    || tool.requires_human_authority_token
                    || !tool.annotations.read_only_hint
                {
                    push_violation(
                        &mut violations,
                        "INT-FMCP-001",
                        &tool.tool_name,
                        "mutates_authority=false verb must map to ToolKind::Read with readOnlyHint=true",
                    );
                }
                let expected_schema_ver = if row.mutates_authority {
                    "fmine.mcp.prepare.v1"
                } else {
                    "fmine.env.v1"
                };
                let actual_schema_ver = tool
                    .output_schema
                    .get("properties")
                    .and_then(|p| p.get("schema_version"))
                    .and_then(|v| v.get("const"))
                    .and_then(JsonValue::as_str);
                if actual_schema_ver != Some(expected_schema_ver) {
                    push_violation(
                        &mut violations,
                        "PO-ADIT-2",
                        &tool.tool_name,
                        format!(
                            "outputSchema schema_version.const {actual_schema_ver:?} != {expected_schema_ver:?}"
                        ),
                    );
                }
            }
        }

        // PO-ADIT-1: all four INV-002 flags pinned const: false in outputSchema.
        let bad_flags = check_inv002_pinned_false(&tool.output_schema);
        if !bad_flags.is_empty() {
            push_violation(
                &mut violations,
                "PO-ADIT-1",
                &tool.tool_name,
                format!("INV-002 flag(s) not pinned const:false: {bad_flags:?}"),
            );
        }

        // PO-ADIT-2: refusal code enum in outputSchema matches fmine_evidence::CATALOG exactly.
        match extract_refusal_code_enum(&tool.output_schema) {
            None => push_violation(
                &mut violations,
                "PO-ADIT-2",
                &tool.tool_name,
                "outputSchema missing refusal.code enum",
            ),
            Some(actual_codes) if actual_codes != expected_refusals => {
                let missing: Vec<&String> = expected_refusals.difference(&actual_codes).collect();
                let extra: Vec<&String> = actual_codes.difference(&expected_refusals).collect();
                push_violation(
                    &mut violations,
                    "PO-ADIT-2",
                    &tool.tool_name,
                    format!(
                        "refusal enum drift against CATALOG (missing={missing:?}, extra={extra:?})"
                    ),
                );
            }
            Some(_) => {}
        }
    }

    // Check no registered verb was dropped from the MCP catalogue.
    for row in registry_verbs {
        if !seen_verb_paths.contains(row.path.as_str()) {
            push_violation(
                &mut violations,
                "PO-ADIT-2",
                &row.path,
                "registered verb missing from MCP catalog",
            );
        }
    }

    // 2. Check cluster partition invariants: 1 <= size <= MAX_CLUSTER_TOOLS (7) and exact tool coverage.
    let mut seen_cluster_names = BTreeSet::new();
    let mut clustered_tools = BTreeMap::<&str, (&str, &str)>::new();
    let mut max_cluster_size = 0usize;

    for cluster in &catalog.clusters {
        if cluster.name.trim().is_empty() {
            push_violation(
                &mut violations,
                "INT-FMCP-001",
                "<cluster>",
                "cluster name must not be empty",
            );
        }
        if !seen_cluster_names.insert(cluster.name.as_str()) {
            push_violation(
                &mut violations,
                "INT-FMCP-001",
                &cluster.name,
                "duplicate MCP cluster name",
            );
        }
        let sz = cluster.tool_names.len();
        if sz > max_cluster_size {
            max_cluster_size = sz;
        }
        if sz == 0 || sz > MAX_CLUSTER_TOOLS {
            push_violation(
                &mut violations,
                "INT-FMCP-001",
                &cluster.name,
                format!("cluster size {sz} outside 1..={MAX_CLUSTER_TOOLS} (§30.3 legibility cap)"),
            );
        }
        for tname in &cluster.tool_names {
            if !seen_tool_names.contains(tname.as_str()) {
                push_violation(
                    &mut violations,
                    "INT-FMCP-001",
                    &cluster.name,
                    format!("cluster references unknown tool {tname:?}"),
                );
            }
            if let Some((prev, _)) = clustered_tools.insert(
                tname.as_str(),
                (cluster.name.as_str(), cluster.subsystem.as_str()),
            ) {
                push_violation(
                    &mut violations,
                    "INT-FMCP-001",
                    tname,
                    format!(
                        "tool assigned to multiple clusters: {prev:?} and {:?}",
                        cluster.name
                    ),
                );
            }
        }
    }

    for tool in &catalog.tools {
        match clustered_tools.get(tool.tool_name.as_str()) {
            None => push_violation(
                &mut violations,
                "INT-FMCP-001",
                &tool.tool_name,
                "tool not assigned to any cluster",
            ),
            Some(&(cname, csub)) => {
                if cname != tool.cluster {
                    push_violation(
                        &mut violations,
                        "INT-FMCP-001",
                        &tool.tool_name,
                        format!(
                            "tool.cluster {:?} disagrees with cluster membership {cname:?}",
                            tool.cluster
                        ),
                    );
                }
                if csub != tool.subsystem {
                    push_violation(
                        &mut violations,
                        "INT-FMCP-001",
                        &tool.tool_name,
                        format!(
                            "tool subsystem {:?} disagrees with cluster {cname:?} subsystem {csub:?}",
                            tool.subsystem
                        ),
                    );
                }
            }
        }
    }

    // 3. Check read-only pilot projection contains zero Prepare/mutating tools and respects <= 7 cap.
    let ro_view = catalog.read_only_view();
    for t in &ro_view.tools {
        if t.kind != ToolKind::Read || t.mutates_authority {
            push_violation(
                &mut violations,
                "INT-FMCP-001",
                &t.tool_name,
                "read_only_view leaked an authority-mutating tool",
            );
        }
    }
    for c in &ro_view.clusters {
        if c.tool_names.is_empty() || c.tool_names.len() > MAX_CLUSTER_TOOLS {
            push_violation(
                &mut violations,
                "INT-FMCP-001",
                &c.name,
                format!(
                    "read_only_view cluster size {} outside 1..={MAX_CLUSTER_TOOLS}",
                    c.tool_names.len()
                ),
            );
        }
    }

    let passed = violations.is_empty();
    let mut enc = Encoder::new_frame(*b"MCPP", 1);
    enc.put_fixed(&registry_sha256);
    enc.put_fixed(&catalog.catalog_digest.0);
    enc.put_u64(registry_verbs.len() as u64);
    enc.put_u64(catalog.tools.len() as u64);
    enc.put_u64(catalog.clusters.len() as u64);
    enc.put_u64(max_cluster_size as u64);
    enc.put_u64(read_only_count as u64);
    enc.put_u64(prepare_count as u64);
    enc.put_u64(expected_refusals.len() as u64);
    enc.put_u8(u8::from(passed));
    enc.put_u64(violations.len() as u64);
    for v in &violations {
        enc.put_str(&v.rule);
        enc.put_str(&v.subject);
        enc.put_str(&v.detail);
    }
    let parity_digest = blake3_hash(&enc.finish());

    ParityReport {
        registry_sha256,
        verb_count: registry_verbs.len(),
        tool_count: catalog.tools.len(),
        cluster_count: catalog.clusters.len(),
        max_cluster_size,
        read_only_tool_count: read_only_count,
        prepare_tool_count: prepare_count,
        refusal_code_count: expected_refusals.len(),
        violations,
        passed,
        parity_digest,
    }
}

/// Load `<workspace_root>/registries/verbs.toml`, project [`McpCatalog`], and run the live
/// `INT-FMCP-001` parity gate against `fmine_evidence::CATALOG`.
pub fn verify_workspace_mcp_parity(workspace_root: &Path) -> Result<ParityReport, Refusal> {
    let path = workspace_root.join(VERBS_REGISTRY_REL_PATH);
    let text = fs::read_to_string(&path).map_err(|e| {
        Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("failed to read {}: {e}", path.display()),
        )
    })?;
    let rows = parse_verbs_registry(&text)?;
    let catalog = project_mcp_catalog(text.as_bytes(), &rows)?;
    let refusal_codes: Vec<&str> = CATALOG.iter().map(|s| s.code).collect();
    Ok(verify_mcp_parity(
        text.as_bytes(),
        &rows,
        &catalog,
        &refusal_codes,
    ))
}
