//! JSON-RPC 2.0 Model Context Protocol (MCP) server, read-mostly / `prepare_*` agent authority
//! guard, confidentiality wall check (`INV-007`), `FMT-ENV-1` / `INV-002` output validator, and
//! subprocess `fmine` executor (`BD-244`, plan §30.3–§30.4).
//! Determinism: BitwisePortable

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use fmine_claim::Confidentiality;
use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{CATALOG, Refusal, RefusalCode};
use fmine_runtime::process::run_program;

use crate::catalog::{ExposureMode, McpCatalog, McpToolSpec, ToolKind};
use crate::json::{JsonValue, MAX_JSON_BYTES, parse_json, to_canonical_json};
use crate::parity::INV002_FLAG_NAMES;

/// MCP protocol revision advertised by `fmine-mcp`.
pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";

/// Mandatory no-claim notice attached to `initialize` instructions and `prepare_*` drafts (`INV-002`).
pub const MCP_NO_CLAIM: &str = "fmine-mcp exposes read-only queries and non-committing prepare_* drafts only. No reserve disclosure claim, no execution authorization, no geotechnical sign-off and no regulatory compliance claim is made. Authority changes require a HumanAuthorityToken.";

/// Result of invoking a read-only `fmine` CLI verb.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolInvocationOutput {
    pub exit_code: i32,
    pub envelope: JsonValue,
}

/// Abstraction over `fmine` CLI execution so unit/integration tests can verify protocol routing,
/// `INV-002` enforcement, and refusal propagation both with deterministic test doubles and with
/// the real `fmine` subprocess binary.
pub trait ToolExecutor {
    fn invoke(
        &self,
        verb_path: &str,
        args: &[String],
        workspace_root: &Path,
    ) -> Result<ToolInvocationOutput, Refusal>;
}

/// Production subprocess executor invoking `fmine --json --workspace <root> <verb...> <args...>`
/// directly via `argv` (never through a shell).
#[derive(Debug, Clone)]
pub struct SubprocessFmineExecutor {
    pub fmine_bin: PathBuf,
}

impl SubprocessFmineExecutor {
    #[must_use]
    pub fn new(fmine_bin: PathBuf) -> Self {
        Self { fmine_bin }
    }
}

impl ToolExecutor for SubprocessFmineExecutor {
    fn invoke(
        &self,
        verb_path: &str,
        args: &[String],
        workspace_root: &Path,
    ) -> Result<ToolInvocationOutput, Refusal> {
        validate_safe_cli_args(args)?;
        let mut argv: Vec<OsString> = vec![
            OsString::from("--json"),
            OsString::from("--workspace"),
            workspace_root.as_os_str().to_os_string(),
        ];
        for seg in verb_path.split(' ') {
            argv.push(OsString::from(seg));
        }
        for arg in args {
            argv.push(OsString::from(arg));
        }
        let piped = run_program(&self.fmine_bin, &argv, b"", MAX_JSON_BYTES).map_err(|e| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("failed to execute {:?}: {e}", self.fmine_bin),
            )
        })?;
        let output = piped.output;
        let stdout = String::from_utf8(output.stdout).map_err(|_| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "fmine CLI emitted non-UTF-8 stdout",
            )
        })?;
        let trimmed = stdout.trim();
        if trimmed.is_empty() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("fmine CLI emitted empty stdout (stderr: {})", stderr.trim()),
            ));
        }
        let envelope = parse_json(trimmed).map_err(|e| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("fmine CLI stdout is not valid FMT-ENV-1 JSON: {}", e.what),
            )
        })?;
        validate_fmt_env_1_json(&envelope)?;
        let exit_code = output.status.code().unwrap_or(9);
        Ok(ToolInvocationOutput {
            exit_code,
            envelope,
        })
    }
}

/// Reject forbidden CLI override flags and NUL bytes in caller-supplied `args` so an MCP caller
/// cannot escape the configured workspace, switch away from `--json`, or inject output-file writes
/// into a read-only tool call.
pub fn validate_safe_cli_args(args: &[String]) -> Result<(), Refusal> {
    for arg in args {
        if arg.contains('\0') {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "MCP tool argument contains NUL byte",
            ));
        }
        if matches!(
            arg.as_str(),
            "--workspace" | "--json" | "--format" | "--output" | "-o"
        ) || arg.starts_with("--workspace=")
            || arg.starts_with("--format=")
            || arg.starts_with("--output=")
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "MCP tool argument {arg:?} is managed by fmine-mcp and cannot be overridden by callers"
                ),
            ));
        }
    }
    Ok(())
}

/// Verify that a live `FMT-ENV-1` JSON envelope satisfies `PO-ADIT-1` (all four `INV-002` flags
/// strictly `false`) and `PO-ADIT-2` (any emitted refusal code exists in `fmine_evidence::CATALOG`).
pub fn validate_fmt_env_1_json(envelope: &JsonValue) -> Result<(), Refusal> {
    let schema_ver = envelope
        .get("schema_version")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "FMT-ENV-1 envelope missing string schema_version",
            )
        })?;
    if schema_ver != "fmine.env.v1" {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            format!(
                "unexpected envelope schema_version {schema_ver:?} (expected \"fmine.env.v1\")"
            ),
        ));
    }
    let flags = envelope
        .get("flags")
        .and_then(JsonValue::as_object)
        .ok_or_else(|| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "FMT-ENV-1 envelope missing flags object (INV-002)",
            )
        })?;
    for &flag in &INV002_FLAG_NAMES {
        if flags.get(flag).and_then(JsonValue::as_bool) != Some(false) {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("INV-002 violation: FMT-ENV-1 flag {flag:?} is not false"),
            ));
        }
    }
    if let Some(refusal) = envelope.get("refusal")
        && !matches!(refusal, JsonValue::Null)
    {
        let code = refusal
            .get("code")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    "FMT-ENV-1 refusal object missing string code",
                )
            })?;
        if !CATALOG.iter().any(|spec| spec.code == code) {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("FMT-ENV-1 emitted unregistered refusal code {code:?} (PO-ADIT-2)"),
            ));
        }
    }
    Ok(())
}

/// Configuration for [`McpServer`].
#[derive(Debug, Clone)]
pub struct McpServerConfig {
    pub workspace_root: PathBuf,
    pub exposure_mode: ExposureMode,
    /// Optional subset of MCP cluster names exposed in this session (None = all clusters).
    pub allowed_clusters: Option<BTreeSet<String>>,
    /// Confidentiality clearance bound to this agent session (`INV-007`, §30.4).
    pub session_clearance: Confidentiality,
    /// Minimum confidentiality label required to access data in this session (defaults to `Public`).
    pub workspace_data_label: Confidentiality,
}

impl McpServerConfig {
    #[must_use]
    pub fn public_read_only(workspace_root: PathBuf) -> Self {
        Self {
            workspace_root,
            exposure_mode: ExposureMode::ReadOnlyPilot,
            allowed_clusters: None,
            session_clearance: Confidentiality::public(),
            workspace_data_label: Confidentiality::public(),
        }
    }
}

/// JSON-RPC 2.0 MCP server projecting [`McpCatalog`] clusters and enforcing `INV-002`, `INV-007`,
/// and §30.3–§30.4 `prepare_*` agent boundaries.
pub struct McpServer<E: ToolExecutor> {
    catalog: McpCatalog,
    config: McpServerConfig,
    executor: E,
}

impl<E: ToolExecutor> McpServer<E> {
    /// Construct and validate an [`McpServer`] (refuses unknown cluster names in `allowed_clusters`).
    pub fn new(catalog: McpCatalog, config: McpServerConfig, executor: E) -> Result<Self, Refusal> {
        let _ = catalog.visible_tools(config.exposure_mode, config.allowed_clusters.as_ref())?;
        Ok(Self {
            catalog,
            config,
            executor,
        })
    }

    #[must_use]
    pub const fn catalog(&self) -> &McpCatalog {
        &self.catalog
    }

    #[must_use]
    pub const fn executor(&self) -> &E {
        &self.executor
    }

    /// Handle one JSON-RPC 2.0 request line, returning `None` for notifications and `Some(json)`
    /// for requests that require a response.
    #[must_use]
    pub fn handle_message(&self, line: &str) -> Option<String> {
        let req = match parse_json(line) {
            Ok(v) => v,
            Err(e) => {
                return Some(to_canonical_json(&jsonrpc_error(
                    JsonValue::Null,
                    -32700,
                    &e.what,
                    Some(refusal_to_json(&e)),
                )));
            }
        };
        let Some(obj) = req.as_object() else {
            return Some(to_canonical_json(&jsonrpc_error(
                JsonValue::Null,
                -32600,
                "JSON-RPC request must be a JSON object",
                None,
            )));
        };
        let id = obj.get("id").cloned();
        if obj.get("jsonrpc").and_then(JsonValue::as_str) != Some("2.0") {
            return Some(to_canonical_json(&jsonrpc_error(
                id.unwrap_or(JsonValue::Null),
                -32600,
                "JSON-RPC field \"jsonrpc\" must equal \"2.0\"",
                None,
            )));
        }
        let Some(method) = obj.get("method").and_then(JsonValue::as_str) else {
            return Some(to_canonical_json(&jsonrpc_error(
                id.unwrap_or(JsonValue::Null),
                -32600,
                "JSON-RPC request missing string \"method\"",
                None,
            )));
        };
        let params = obj.get("params");

        // Notifications carry no `id` and expect no reply per JSON-RPC 2.0.
        let req_id = id?;
        let response = match method {
            "initialize" => self.handle_initialize(req_id),
            "ping" => jsonrpc_ok(req_id, JsonValue::object([])),
            "tools/list" => self.handle_tools_list(req_id, params),
            "tools/call" => self.handle_tools_call(req_id, params),
            other => jsonrpc_error(
                req_id,
                -32601,
                &format!("unknown MCP method {other:?}"),
                None,
            ),
        };
        Some(to_canonical_json(&response))
    }

    /// Run a newline-delimited JSON-RPC 2.0 MCP loop over `(reader, writer)`.
    pub fn serve_stdio<R: BufRead, W: Write>(
        &self,
        mut reader: R,
        mut writer: W,
    ) -> Result<(), Refusal> {
        let mut line = String::new();
        loop {
            line.clear();
            let n = reader.read_line(&mut line).map_err(|e| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    format!("fmine-mcp stdin read failed: {e}"),
                )
            })?;
            if n == 0 {
                return Ok(());
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(reply) = self.handle_message(trimmed) {
                writer.write_all(reply.as_bytes()).map_err(|e| {
                    Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        format!("fmine-mcp stdout write failed: {e}"),
                    )
                })?;
                writer.write_all(b"\n").map_err(|e| {
                    Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        format!("fmine-mcp stdout newline failed: {e}"),
                    )
                })?;
                writer.flush().map_err(|e| {
                    Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        format!("fmine-mcp stdout flush failed: {e}"),
                    )
                })?;
            }
        }
    }

    fn handle_initialize(&self, id: JsonValue) -> JsonValue {
        let result = JsonValue::object([
            (
                "protocolVersion",
                JsonValue::Str(MCP_PROTOCOL_VERSION.to_string()),
            ),
            (
                "capabilities",
                JsonValue::object([(
                    "tools",
                    JsonValue::object([("listChanged", JsonValue::Bool(false))]),
                )]),
            ),
            (
                "serverInfo",
                JsonValue::object([
                    ("name", JsonValue::Str("fmine-mcp".to_string())),
                    (
                        "version",
                        JsonValue::Str(env!("CARGO_PKG_VERSION").to_string()),
                    ),
                ]),
            ),
            (
                "instructions",
                JsonValue::Str(format!(
                    "{MCP_NO_CLAIM} Exposure mode: {}.",
                    self.config.exposure_mode.as_str()
                )),
            ),
        ]);
        jsonrpc_ok(id, result)
    }

    fn handle_tools_list(&self, id: JsonValue, params: Option<&JsonValue>) -> JsonValue {
        let mut effective_clusters = self.config.allowed_clusters.clone();
        if let Some(req_cluster) = params
            .and_then(|p| p.get("cluster"))
            .and_then(JsonValue::as_str)
        {
            if let Some(ref allowed) = effective_clusters
                && !allowed.contains(req_cluster)
            {
                let r = Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!("cluster {req_cluster:?} is not enabled in this fmine-mcp session"),
                );
                return jsonrpc_error(id, -32602, &r.what, Some(refusal_to_json(&r)));
            }
            let mut single = BTreeSet::new();
            single.insert(req_cluster.to_string());
            effective_clusters = Some(single);
        }

        let tools = match self
            .catalog
            .visible_tools(self.config.exposure_mode, effective_clusters.as_ref())
        {
            Ok(list) => list,
            Err(r) => return jsonrpc_error(id, -32602, &r.what, Some(refusal_to_json(&r))),
        };
        let tool_json: Vec<JsonValue> = tools
            .into_iter()
            .map(McpToolSpec::to_mcp_tool_json)
            .collect();
        jsonrpc_ok(
            id,
            JsonValue::object([("tools", JsonValue::Array(tool_json))]),
        )
    }

    fn handle_tools_call(&self, id: JsonValue, params: Option<&JsonValue>) -> JsonValue {
        let Some(p) = params.and_then(JsonValue::as_object) else {
            return jsonrpc_error(id, -32602, "tools/call requires params object", None);
        };
        let Some(name) = p.get("name").and_then(JsonValue::as_str) else {
            return jsonrpc_error(id, -32602, "tools/call requires string params.name", None);
        };
        let arguments = match p.get("arguments") {
            None | Some(JsonValue::Null) => BTreeMap::new(),
            Some(JsonValue::Object(map)) => map.clone(),
            Some(_) => {
                return jsonrpc_error(
                    id,
                    -32602,
                    "tools/call params.arguments must be a JSON object",
                    None,
                );
            }
        };

        // 1. Confidentiality wall gate (INV-007) before any tool executes.
        if let Some(code) = self
            .config
            .workspace_data_label
            .refusal_over(&self.config.session_clearance)
        {
            let r = Refusal::new(
                code,
                "agent session clearance cannot read walled workspace data (INV-007, §30.4)",
            );
            return jsonrpc_ok(id, mcp_refusal_tool_result(name, &r));
        }

        // 2. Look up tool and enforce cluster + exposure-mode boundaries.
        let Some(tool) = self.catalog.tool_by_name(name) else {
            let r = Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("unknown MCP tool {name:?}"),
            );
            return jsonrpc_error(id, -32602, &r.what, Some(refusal_to_json(&r)));
        };
        if let Some(ref allowed) = self.config.allowed_clusters
            && !allowed.contains(&tool.cluster)
        {
            let r = Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "MCP tool {name:?} (cluster {:?}) is outside this session's allowed clusters",
                    tool.cluster
                ),
            );
            return jsonrpc_error(id, -32602, &r.what, Some(refusal_to_json(&r)));
        }

        // Enforce inputSchema additionalProperties: false and parse optional `args: string[]`.
        for key in arguments.keys() {
            let allowed_key = match tool.kind {
                ToolKind::Read => key == "args",
                ToolKind::Prepare => {
                    matches!(key.as_str(), "args" | "idempotency_key" | "rationale")
                }
            };
            if !allowed_key {
                let r = Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "unexpected argument field {key:?} for MCP tool {name:?} (additionalProperties=false)"
                    ),
                );
                return jsonrpc_ok(id, mcp_refusal_tool_result(&tool.verb_path, &r));
            }
        }
        let args = match parse_args_field(&arguments) {
            Ok(v) => v,
            Err(r) => return jsonrpc_ok(id, mcp_refusal_tool_result(&tool.verb_path, &r)),
        };

        // 3. Authority discipline (§30.3 & §30.4): agents NEVER write authority directly.
        if tool.kind == ToolKind::Prepare {
            if self.config.exposure_mode == ExposureMode::ReadOnlyPilot {
                let r = Refusal::new(
                    RefusalCode::MissingHumanToken304,
                    format!(
                        "tool {name:?} mutates authority and is blocked in read-only pilot mode (§30.4)"
                    ),
                );
                return jsonrpc_ok(id, mcp_refusal_tool_result(&tool.verb_path, &r));
            }
            if let Err(r) = validate_safe_cli_args(&args) {
                return jsonrpc_ok(id, mcp_refusal_tool_result(&tool.verb_path, &r));
            }
            let Some(idem) = arguments
                .get("idempotency_key")
                .and_then(JsonValue::as_str)
                .filter(|s| !s.trim().is_empty())
            else {
                let r = Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "prepare tool {name:?} requires a non-empty string idempotency_key (§30.2, §30.4)"
                    ),
                );
                return jsonrpc_ok(id, mcp_refusal_tool_result(&tool.verb_path, &r));
            };
            let rationale = match arguments.get("rationale") {
                None => "",
                Some(JsonValue::Str(s)) => s.as_str(),
                Some(_) => {
                    let r = Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        "prepare tool arguments.rationale must be a string",
                    );
                    return jsonrpc_ok(id, mcp_refusal_tool_result(&tool.verb_path, &r));
                }
            };
            let draft = build_prepare_draft_envelope(tool, &args, idem, rationale);
            let text = to_canonical_json(&draft);
            return jsonrpc_ok(
                id,
                JsonValue::object([
                    (
                        "content",
                        JsonValue::Array(vec![JsonValue::object([
                            ("type", JsonValue::Str("text".to_string())),
                            ("text", JsonValue::Str(text)),
                        ])]),
                    ),
                    ("structuredContent", draft),
                    ("isError", JsonValue::Bool(false)),
                ]),
            );
        }

        // 4. Read-only tool: invoke executor, enforce INV-002 & CATALOG refusal parity, and return.
        if let Err(r) = validate_safe_cli_args(&args) {
            return jsonrpc_ok(id, mcp_refusal_tool_result(&tool.verb_path, &r));
        }
        match self
            .executor
            .invoke(&tool.verb_path, &args, &self.config.workspace_root)
        {
            Ok(out) => {
                if let Err(r) = validate_fmt_env_1_json(&out.envelope) {
                    return jsonrpc_ok(id, mcp_refusal_tool_result(&tool.verb_path, &r));
                }
                let is_err = out.exit_code != 0
                    || out.envelope.get("status").and_then(JsonValue::as_str) != Some("ok");
                let text = to_canonical_json(&out.envelope);
                jsonrpc_ok(
                    id,
                    JsonValue::object([
                        (
                            "content",
                            JsonValue::Array(vec![JsonValue::object([
                                ("type", JsonValue::Str("text".to_string())),
                                ("text", JsonValue::Str(text)),
                            ])]),
                        ),
                        ("structuredContent", out.envelope),
                        ("isError", JsonValue::Bool(is_err)),
                    ]),
                )
            }
            Err(r) => jsonrpc_ok(id, mcp_refusal_tool_result(&tool.verb_path, &r)),
        }
    }
}

fn parse_args_field(arguments: &BTreeMap<String, JsonValue>) -> Result<Vec<String>, Refusal> {
    let Some(val) = arguments.get("args") else {
        return Ok(Vec::new());
    };
    let arr = val.as_array().ok_or_else(|| {
        Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "arguments.args must be an array of strings",
        )
    })?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item.as_str().ok_or_else(|| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "every element of arguments.args must be a string",
            )
        })?;
        out.push(s.to_string());
    }
    Ok(out)
}

fn inv002_flags_false_json() -> JsonValue {
    JsonValue::object([
        ("reserve_disclosure_claim", JsonValue::Bool(false)),
        ("execution_authorized", JsonValue::Bool(false)),
        ("geotechnical_signoff", JsonValue::Bool(false)),
        ("regulatory_compliance_claim", JsonValue::Bool(false)),
    ])
}

fn build_prepare_draft_envelope(
    tool: &McpToolSpec,
    args: &[String],
    idempotency_key: &str,
    rationale: &str,
) -> JsonValue {
    let mut enc = Encoder::new_frame(*b"MCPP", 2);
    enc.put_str(&tool.tool_name);
    enc.put_str(&tool.verb_path);
    enc.put_str(idempotency_key);
    enc.put_str(rationale);
    enc.put_u64(args.len() as u64);
    for a in args {
        enc.put_str(a);
    }
    let prepare_digest = blake3_hash(&enc.finish());

    let mut human_cmd = vec!["fmine".to_string()];
    human_cmd.extend(tool.verb_path.split(' ').map(str::to_string));
    human_cmd.extend(args.iter().cloned());

    JsonValue::object([
        (
            "schema_version",
            JsonValue::Str("fmine.mcp.prepare.v1".to_string()),
        ),
        ("verb", JsonValue::Str(tool.verb_path.clone())),
        ("tool_name", JsonValue::Str(tool.tool_name.clone())),
        ("status", JsonValue::Str("prepared".to_string())),
        ("evidence_class", JsonValue::Str("AgentUpload".to_string())),
        (
            "review_state",
            JsonValue::Str("REVIEW_REQUIRED".to_string()),
        ),
        ("requires_human_authority_token", JsonValue::Bool(true)),
        (
            "idempotency_key",
            JsonValue::Str(idempotency_key.to_string()),
        ),
        ("rationale", JsonValue::Str(rationale.to_string())),
        (
            "human_command",
            JsonValue::Array(human_cmd.into_iter().map(JsonValue::Str).collect()),
        ),
        ("prepare_digest", JsonValue::Str(prepare_digest.to_hex())),
        ("flags", inv002_flags_false_json()),
        ("no_claim", JsonValue::Str(MCP_NO_CLAIM.to_string())),
        ("refusal", JsonValue::Null),
    ])
}

fn refusal_to_json(r: &Refusal) -> JsonValue {
    JsonValue::object([
        ("code", JsonValue::Str(r.code.to_string())),
        ("exit_code", JsonValue::Int(i64::from(r.exit_code))),
        ("what", JsonValue::Str(r.what.clone())),
        ("fix", JsonValue::Str(r.fix.to_string())),
    ])
}

fn mcp_refusal_tool_result(verb: &str, r: &Refusal) -> JsonValue {
    let env = JsonValue::object([
        ("schema_version", JsonValue::Str("fmine.env.v1".to_string())),
        ("verb", JsonValue::Str(verb.to_string())),
        ("status", JsonValue::Str("refused".to_string())),
        ("exit_code", JsonValue::Int(i64::from(r.exit_code))),
        ("flags", inv002_flags_false_json()),
        ("no_claim", JsonValue::Str(MCP_NO_CLAIM.to_string())),
        ("refusal", refusal_to_json(r)),
    ]);
    let text = to_canonical_json(&env);
    JsonValue::object([
        (
            "content",
            JsonValue::Array(vec![JsonValue::object([
                ("type", JsonValue::Str("text".to_string())),
                ("text", JsonValue::Str(text)),
            ])]),
        ),
        ("structuredContent", env),
        ("isError", JsonValue::Bool(true)),
    ])
}

fn jsonrpc_ok(id: JsonValue, result: JsonValue) -> JsonValue {
    JsonValue::object([
        ("jsonrpc", JsonValue::Str("2.0".to_string())),
        ("id", id),
        ("result", result),
    ])
}

fn jsonrpc_error(id: JsonValue, code: i64, message: &str, data: Option<JsonValue>) -> JsonValue {
    let mut err = BTreeMap::new();
    err.insert("code".to_string(), JsonValue::Int(code));
    err.insert("message".to_string(), JsonValue::Str(message.to_string()));
    if let Some(d) = data {
        err.insert("data".to_string(), d);
    }
    JsonValue::object([
        ("jsonrpc", JsonValue::Str("2.0".to_string())),
        ("id", id),
        ("error", JsonValue::Object(err)),
    ])
}
