//! JSON-RPC 2.0 Model Context Protocol (MCP) server, read-mostly / `prepare_*` agent authority
//! guard, confidentiality wall check (`INV-007`), `FMT-ENV-1` / `INV-002` output validator, and
//! subprocess `fmine` executor (`BD-244`, plan §30.3–§30.4).
//! Determinism: BitwisePortable

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use fmine_authz::macaroon::{Caveat, FmKeyRing, Macaroon, PrincipalKind};
use fmine_authz::wall::{
    AccessAction, AccessDecision, AccessLog, BoundaryCheckRecord, BoundaryOutput,
    CompiledClearance, DisclosureCalendar, NonInterferenceObject, NonInterferenceRequest,
    NonInterferenceVerdict, VerbDeterminism, check_wall_non_interference, compile_clearance,
};
use fmine_claim::{Confidentiality, LabelRegistry};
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

/// Per-call audit record emitted for every MCP `tools/call` (`bd-onu6`, plan §30.4, §31.1).
///
/// Links each tool invocation and its canonical argument digest to its hash-chained
/// [`fmine_authz::wall::AccessEvent`] digest in the server's [`AccessLog`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpCallAuditRecord {
    pub tool: String,
    pub args_digest: String,
    pub exit_code: i32,
    pub refusal_code: Option<String>,
    pub access_event_id: String,
    pub access_seq: u64,
}

impl McpCallAuditRecord {
    /// Renders the canonical one-line audit JSON object (`tool`, `args_digest`, `exit`,
    /// `refusal_code`, `access_event_id`) required by `bd-onu6`.
    #[must_use]
    pub fn to_json(&self) -> JsonValue {
        JsonValue::object([
            ("tool", JsonValue::Str(self.tool.clone())),
            ("args_digest", JsonValue::Str(self.args_digest.clone())),
            ("exit", JsonValue::Int(i64::from(self.exit_code))),
            (
                "refusal_code",
                self.refusal_code
                    .as_ref()
                    .map_or(JsonValue::Null, |c| JsonValue::Str(c.clone())),
            ),
            (
                "access_event_id",
                JsonValue::Str(self.access_event_id.clone()),
            ),
        ])
    }
}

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

    /// Session-aware variant that lets `SubprocessFmineExecutor` attach the server-bound caveated
    /// clearance token (`--clearance-token`, `--now-ns`) to pinned historical `fmined` trace calls
    /// without ever allowing untrusted MCP callers to supply those flags.
    fn invoke_with_session(
        &self,
        verb_path: &str,
        args: &[String],
        workspace_root: &Path,
        _clearance_token_path: Option<&Path>,
        _token_now_ns: Option<i64>,
    ) -> Result<ToolInvocationOutput, Refusal> {
        self.invoke(verb_path, args, workspace_root)
    }
}

/// Production subprocess executor invoking `fmine --json --workspace <root> <verb...> <args...>`
/// directly via `argv` (never through a shell).
#[derive(Debug, Clone)]
pub struct SubprocessFmineExecutor {
    pub fmine_bin: PathBuf,
    /// Optional server-owned `fmined` binary forwarded via `--fmined-bin` on socket-backed
    /// historical `claim trace` calls.
    pub fmined_bin: Option<PathBuf>,
}

impl SubprocessFmineExecutor {
    #[must_use]
    pub fn new(fmine_bin: PathBuf) -> Self {
        Self {
            fmine_bin,
            fmined_bin: None,
        }
    }

    /// Configures the server-owned `fmined` executable used for `--socket` historical trace calls.
    #[must_use]
    pub fn with_fmined_bin(mut self, fmined_bin: PathBuf) -> Self {
        self.fmined_bin = Some(fmined_bin);
        self
    }

    /// Builds the `fmine` subprocess `argv` for a read-only tool call after rejecting forbidden
    /// caller-supplied override flags (`validate_safe_cli_args`).
    pub fn build_argv(
        &self,
        verb_path: &str,
        args: &[String],
        workspace_root: &Path,
        clearance_token_path: Option<&Path>,
        token_now_ns: Option<i64>,
    ) -> Result<Vec<OsString>, Refusal> {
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
        let has_socket = args
            .iter()
            .any(|a| a == "--socket" || a.starts_with("--socket="));
        let is_socket_trace = verb_path == "claim trace" && has_socket;
        let is_socket_doctor = verb_path == "doctor" && has_socket;
        if is_socket_trace
            && let (Some(tok_path), Some(now_ns)) = (clearance_token_path, token_now_ns)
        {
            argv.push(OsString::from("--clearance-token"));
            argv.push(tok_path.as_os_str().to_os_string());
            argv.push(OsString::from("--now-ns"));
            argv.push(OsString::from(now_ns.to_string()));
        }
        if (is_socket_trace || is_socket_doctor)
            && let Some(ref fmined) = self.fmined_bin
        {
            argv.push(OsString::from("--fmined-bin"));
            argv.push(fmined.as_os_str().to_os_string());
        }
        Ok(argv)
    }

    fn execute_argv(&self, argv: &[OsString]) -> Result<ToolInvocationOutput, Refusal> {
        let piped = run_program(&self.fmine_bin, argv, b"", MAX_JSON_BYTES).map_err(|e| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("failed to execute {:?}: {e}", self.fmine_bin),
            )
        })?;
        let output = piped.output;
        if output.status.success()
            && let Some(err) = piped.input_error
        {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("fmine CLI stdin write failed: {err}"),
            ));
        }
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

impl ToolExecutor for SubprocessFmineExecutor {
    fn invoke(
        &self,
        verb_path: &str,
        args: &[String],
        workspace_root: &Path,
    ) -> Result<ToolInvocationOutput, Refusal> {
        self.invoke_with_session(verb_path, args, workspace_root, None, None)
    }

    fn invoke_with_session(
        &self,
        verb_path: &str,
        args: &[String],
        workspace_root: &Path,
        clearance_token_path: Option<&Path>,
        token_now_ns: Option<i64>,
    ) -> Result<ToolInvocationOutput, Refusal> {
        let argv = self.build_argv(
            verb_path,
            args,
            workspace_root,
            clearance_token_path,
            token_now_ns,
        )?;
        self.execute_argv(&argv)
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
            "--workspace"
                | "--json"
                | "--format"
                | "--output"
                | "--out-dir"
                | "-o"
                | "--clearance-token"
                | "--now-ns"
                | "--fmined-bin"
        ) || arg.starts_with("--workspace=")
            || arg.starts_with("--json=")
            || arg.starts_with("--format=")
            || arg.starts_with("--output=")
            || arg.starts_with("--out-dir=")
            || arg.starts_with("-o")
            || arg.starts_with("--clearance-token=")
            || arg.starts_with("--now-ns=")
            || arg.starts_with("--fmined-bin=")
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
/// strictly `false`) and `PO-ADIT-2` (structural envelope fields and any emitted refusal code exist
/// in `fmine_evidence::CATALOG`).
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
    let verb = envelope
        .get("verb")
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    if verb.trim().is_empty() {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "FMT-ENV-1 envelope missing non-empty string verb",
        ));
    }
    let status = envelope
        .get("status")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "FMT-ENV-1 envelope missing string status",
            )
        })?;
    if !matches!(status, "ok" | "refused" | "usage_error") {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            format!("FMT-ENV-1 envelope has invalid status {status:?}"),
        ));
    }
    let exit_code = envelope
        .get("exit_code")
        .and_then(JsonValue::as_i64)
        .ok_or_else(|| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "FMT-ENV-1 envelope missing integer exit_code",
            )
        })?;
    if !(0..=9).contains(&exit_code) {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            format!("FMT-ENV-1 envelope exit_code {exit_code} outside 0..=9"),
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
    match envelope.get("refusal") {
        None | Some(JsonValue::Null) => {
            if status == "refused" {
                return Err(Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    "FMT-ENV-1 envelope has status=\"refused\" with null or missing refusal object",
                ));
            }
        }
        Some(refusal) => {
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
            let r_exit = refusal
                .get("exit_code")
                .and_then(JsonValue::as_i64)
                .ok_or_else(|| {
                    Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        "FMT-ENV-1 refusal object missing integer exit_code",
                    )
                })?;
            if !(1..=9).contains(&r_exit) {
                return Err(Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    format!("FMT-ENV-1 refusal exit_code {r_exit} outside 1..=9"),
                ));
            }
            if refusal
                .get("what")
                .and_then(JsonValue::as_str)
                .is_none_or(str::is_empty)
                || refusal
                    .get("fix")
                    .and_then(JsonValue::as_str)
                    .is_none_or(str::is_empty)
            {
                return Err(Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    "FMT-ENV-1 refusal object missing non-empty what/fix",
                ));
            }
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
    /// Principal category recorded in every [`fmine_authz::wall::AccessEvent`] (§30.4, §31.1).
    pub principal_kind: PrincipalKind,
    /// Stable principal identifier recorded in every `AccessEvent` (§30.4, §31.1).
    pub principal_id: String,
    /// Whether the bound principal carries `Caveat::MnpiRelease` (strictly forbidden for non-humans).
    pub can_release_mnpi: bool,
    /// Whether the bound principal carries `Caveat::CrossVenture`.
    pub can_cross_venture: bool,
    /// Optional recorded `RISK-17` decision identifier gating pilot MCP activation (`bd-onu6`, AC 4).
    pub risk_17_decision_id: Option<String>,
    /// When `true`, [`McpServer::new`] refuses to start without a valid `risk_17_decision_id`
    /// (`FMINE-REF-304`, `bd-onu6` AC 4).
    pub require_risk_17_decision: bool,
    /// Optional server-owned path to the `FMT-MAC-1` clearance macaroon file forwarded by
    /// [`SubprocessFmineExecutor`] on socket-backed historical `claim trace` calls.
    pub clearance_token_path: Option<PathBuf>,
    /// Optional server-pinned `fmined` Unix socket path. Required whenever `clearance_token_path`
    /// is configured so an untrusted caller cannot redirect `--socket` to exfiltrate the macaroon.
    pub allowed_fmined_socket: Option<PathBuf>,
    /// Deterministic timestamp (ns) bound to `clearance_token_path`, `AccessLog` records, and
    /// `DisclosureCalendar` blackout evaluation.
    pub token_now_ns: Option<i64>,
    /// Optional validated issuer [`DisclosureCalendar`] (`BD-348`, `bd-rxeb`) supplying `t_pub`
    /// and blackout windows for `Public`-clearance MCP sessions.
    pub disclosure_calendar: Option<DisclosureCalendar>,
    /// Issuer name looked up in `disclosure_calendar` (required when `disclosure_calendar` is set).
    pub disclosure_issuer: Option<String>,
    /// When `true`, refuses `Public`-clearance `tools/call` and wall-crossing checks during an
    /// active issuer blackout window (`FMINE-REF-301`, requires `disclosure_calendar` + `token_now_ns`).
    pub block_public_during_blackout: bool,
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
            principal_kind: PrincipalKind::Agent,
            principal_id: "mcp-agent".to_string(),
            can_release_mnpi: false,
            can_cross_venture: false,
            risk_17_decision_id: None,
            require_risk_17_decision: false,
            clearance_token_path: None,
            allowed_fmined_socket: None,
            token_now_ns: None,
            disclosure_calendar: None,
            disclosure_issuer: None,
            block_public_during_blackout: false,
        }
    }

    /// Pilot-node read-only agent configuration (`bd-onu6`): sets `ExposureMode::ReadOnlyPilot`
    /// and requires a recorded `RISK-17` decision id (`FMINE-REF-304` if omitted or blank).
    #[must_use]
    pub fn pilot_read_only(workspace_root: PathBuf, risk_17_decision_id: Option<String>) -> Self {
        Self {
            risk_17_decision_id,
            require_risk_17_decision: true,
            ..Self::public_read_only(workspace_root)
        }
    }

    /// Compiles and verifies a first-party caveated [`Macaroon`] against `keyring` and `registry`
    /// at `now_ns`, binding the resulting principal identity and [`Confidentiality`] clearance
    /// onto this session configuration (`§30.4`, `§31.1`, `bd-onu6`).
    pub fn bind_caveated_token(
        mut self,
        keyring: &FmKeyRing,
        token: &Macaroon,
        registry: &LabelRegistry,
        now_ns: i64,
    ) -> Result<Self, Refusal> {
        let compiled =
            compile_clearance(keyring, token, registry, now_ns).map_err(|e| e.to_refusal())?;
        if self.exposure_mode == ExposureMode::ReadOnlyPilot {
            for caveat in &token.caveats {
                if let Caveat::Scope(scope) = caveat
                    && is_mutating_scope(scope)
                {
                    return Err(Refusal::new(
                        RefusalCode::MissingHumanToken304,
                        format!(
                            "read-only pilot MCP session refuses mutating token scope {scope:?} (§30.4)"
                        ),
                    ));
                }
            }
        }
        self.principal_kind = compiled.principal_kind;
        self.principal_id = compiled.principal_id;
        self.session_clearance = compiled.clearance;
        self.can_release_mnpi = compiled.can_release_mnpi;
        self.can_cross_venture = compiled.can_cross_venture;
        self.token_now_ns = Some(now_ns);
        Ok(self)
    }

    /// Attaches the server-owned path to the `FMT-MAC-1` macaroon file forwarded on `--socket`
    /// historical `claim trace` calls. Preserves the verified `token_now_ns` established by
    /// [`Self::bind_caveated_token`] so the verification timestamp cannot drift after binding.
    /// Pair with [`Self::with_allowed_fmined_socket`] so callers cannot redirect `--socket`.
    #[must_use]
    pub fn with_clearance_token_path(mut self, path: PathBuf) -> Self {
        self.clearance_token_path = Some(path);
        self
    }

    /// Pins the single `fmined` Unix socket path callers may query via `--socket`. Mandatory when
    /// [`Self::with_clearance_token_path`] is set so callers cannot exfiltrate server macaroons.
    #[must_use]
    pub fn with_allowed_fmined_socket(mut self, socket: PathBuf) -> Self {
        self.allowed_fmined_socket = Some(socket);
        self
    }

    /// Attaches a validated issuer [`DisclosureCalendar`] (`BD-348`, `bd-rxeb`) used to compute
    /// `t_pub` and evaluate issuer blackout windows for `Public` recipients.
    #[must_use]
    pub fn with_disclosure_calendar(
        mut self,
        calendar: DisclosureCalendar,
        issuer: impl Into<String>,
    ) -> Self {
        self.disclosure_calendar = Some(calendar);
        self.disclosure_issuer = Some(issuer.into());
        self
    }

    /// Enables or disables fail-closed blackout blocking (`FMINE-REF-301`) for `Public` sessions
    /// during declared issuer blackout windows. Requires [`Self::with_disclosure_calendar`] and an
    /// explicit `token_now_ns`.
    #[must_use]
    pub fn with_block_public_during_blackout(mut self, block: bool) -> Self {
        self.block_public_during_blackout = block;
        self
    }

    fn compiled_clearance(&self) -> CompiledClearance {
        CompiledClearance {
            principal_kind: self.principal_kind,
            principal_id: self.principal_id.clone(),
            clearance: self.session_clearance.clone(),
            can_release_mnpi: self.can_release_mnpi,
            can_cross_venture: self.can_cross_venture,
        }
    }
}

/// JSON-RPC 2.0 MCP server projecting [`McpCatalog`] clusters and enforcing `INV-002`, `INV-007`,
/// hash-chained `AccessLog` auditing (`§31.1`), `RISK-17` pilot gating (`bd-onu6`), and
/// §30.3–§30.4 `prepare_*` agent boundaries.
pub struct McpServer<E: ToolExecutor> {
    catalog: McpCatalog,
    config: McpServerConfig,
    executor: E,
    access_log: Mutex<AccessLog>,
    call_audit: Mutex<Vec<McpCallAuditRecord>>,
}

impl<E: ToolExecutor> McpServer<E> {
    /// Construct and validate an [`McpServer`], enforcing cluster validity, principal sanity,
    /// `§31.1` non-human `mnpi_release` prohibition, and `RISK-17` pilot gating (`bd-onu6`).
    pub fn new(catalog: McpCatalog, config: McpServerConfig, executor: E) -> Result<Self, Refusal> {
        let _ = catalog.visible_tools(config.exposure_mode, config.allowed_clusters.as_ref())?;
        if config.principal_id.is_empty()
            || config.principal_id.len() > 256
            || config.principal_id.trim() != config.principal_id
            || config.principal_id.chars().any(char::is_control)
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "fmine-mcp principal_id must be a trimmed non-empty string (<= 256 bytes, no control chars)",
            ));
        }
        if config.can_release_mnpi && config.principal_kind != PrincipalKind::Human {
            return Err(Refusal::new(
                RefusalCode::MnpiWall301,
                format!(
                    "non-human MCP principal ({:?} {:?}) cannot hold mnpi_release (§30.4, §31.1)",
                    config.principal_kind, config.principal_id
                ),
            ));
        }
        if config
            .allowed_fmined_socket
            .as_ref()
            .is_some_and(|p| p.as_os_str().is_empty())
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "allowed_fmined_socket must be a non-empty path when configured",
            ));
        }
        if config.clearance_token_path.is_some() && config.token_now_ns.is_none() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "clearance_token_path requires token_now_ns to be set",
            ));
        }
        if config.clearance_token_path.is_some() && config.allowed_fmined_socket.is_none() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "clearance_token_path requires allowed_fmined_socket to pin the target fmined socket",
            ));
        }
        if config.disclosure_calendar.is_some() {
            match config.disclosure_issuer.as_deref() {
                Some(iss) if is_valid_risk_17_id(iss) => {}
                _ => {
                    return Err(Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        "disclosure_calendar requires a valid non-empty disclosure_issuer",
                    ));
                }
            }
        } else if config.disclosure_issuer.is_some() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "disclosure_issuer requires disclosure_calendar to be configured",
            ));
        }
        if config.block_public_during_blackout
            && (config.disclosure_calendar.is_none() || config.token_now_ns.is_none())
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "block_public_during_blackout requires both disclosure_calendar and explicit token_now_ns",
            ));
        }
        if config.require_risk_17_decision {
            match config.risk_17_decision_id.as_deref() {
                Some(id) if is_valid_risk_17_id(id) => {}
                _ => {
                    return Err(Refusal::new(
                        RefusalCode::MissingHumanToken304,
                        "pilot read-only MCP slice cannot start without a recorded RISK-17 decision id in node configuration (bd-onu6, plan RISK-17)",
                    ));
                }
            }
        } else if let Some(ref id) = config.risk_17_decision_id
            && !is_valid_risk_17_id(id)
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "risk_17_decision_id must be a trimmed non-empty string (<= 128 bytes, no control chars)",
            ));
        }
        Ok(Self {
            catalog,
            config,
            executor,
            access_log: Mutex::new(AccessLog::new()),
            call_audit: Mutex::new(Vec::new()),
        })
    }

    #[must_use]
    pub const fn catalog(&self) -> &McpCatalog {
        &self.catalog
    }

    #[must_use]
    pub const fn config(&self) -> &McpServerConfig {
        &self.config
    }

    #[must_use]
    pub const fn executor(&self) -> &E {
        &self.executor
    }

    /// Returns a cloned snapshot of the hash-chained [`AccessLog`] recorded across this session.
    pub fn access_log_snapshot(&self) -> Result<AccessLog, Refusal> {
        let guard = self.access_log.lock().map_err(|_| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "fmine-mcp access log lock poisoned",
            )
        })?;
        Ok(guard.clone())
    }

    /// Verifies every hash link in the session's [`AccessLog`] chain (`§31.1`).
    pub fn verify_access_log_chain(&self) -> Result<bool, Refusal> {
        let guard = self.access_log.lock().map_err(|_| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "fmine-mcp access log lock poisoned",
            )
        })?;
        Ok(guard.verify_chain())
    }

    /// Returns a snapshot of every per-call [`McpCallAuditRecord`] emitted during this session.
    pub fn call_audit_records(&self) -> Result<Vec<McpCallAuditRecord>, Refusal> {
        let guard = self.call_audit.lock().map_err(|_| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "fmine-mcp call audit lock poisoned",
            )
        })?;
        Ok(guard.clone())
    }

    /// Evaluates a deterministic MCP tool output across a confidentiality wall boundary (`BD-348`,
    /// `bd-rxeb`) via [`check_wall_non_interference`].
    ///
    /// Enforces catalog membership, cluster scope, `ToolKind::Read` exclusivity (refusing
    /// `Prepare` tools with `FMINE-REF-304`), macaroon-bound `token_now_ns` consistency, optional
    /// issuer blackout blocking (`FMINE-REF-301`), and `DisclosureCalendar`-derived `t_pub` cuts
    /// for `Public` recipients. Every boundary check — including internal-only inclusion-minimal
    /// influencer IDs — is recorded directly into this server's hash-chained [`AccessLog`] and
    /// linked to a [`McpCallAuditRecord`].
    pub fn check_wall_crossing<T, F>(
        &self,
        tool_name: &str,
        determinism: VerbDeterminism,
        recipient_id: &str,
        now_ns: i64,
        store: &[NonInterferenceObject<T>],
        eval: F,
    ) -> Result<NonInterferenceVerdict, Refusal>
    where
        F: Fn(&[&NonInterferenceObject<T>]) -> BoundaryOutput,
    {
        let mut enc = Encoder::new_frame(*b"MCWC", 1);
        enc.put_str(tool_name);
        enc.put_str(recipient_id);
        enc.put_i64(now_ns);
        let args_digest = blake3_hash(&enc.finish()).to_hex();

        if !is_valid_risk_17_id(recipient_id) {
            let r = Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "wall-crossing recipient_id must be a trimmed non-empty string (<= 128 bytes, no control chars)",
            );
            self.audit_refusal_call_at(
                tool_name,
                &args_digest,
                AccessAction::PublicExport,
                &r,
                now_ns,
            )?;
            return Err(r);
        }

        let Some(tool) = self.catalog.tool_by_name(tool_name) else {
            let r = Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("unknown MCP tool {tool_name:?} at wall boundary"),
            );
            self.audit_refusal_call_at(
                tool_name,
                &args_digest,
                AccessAction::PublicExport,
                &r,
                now_ns,
            )?;
            return Err(r);
        };
        if let Some(ref allowed) = self.config.allowed_clusters
            && !allowed.contains(&tool.cluster)
        {
            let r = Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "MCP tool {tool_name:?} (cluster {:?}) is outside this session's allowed clusters",
                    tool.cluster
                ),
            );
            self.audit_refusal_call_at(
                tool_name,
                &args_digest,
                AccessAction::PublicExport,
                &r,
                now_ns,
            )?;
            return Err(r);
        }
        if tool.kind == ToolKind::Prepare {
            let r = Refusal::new(
                RefusalCode::MissingHumanToken304,
                format!(
                    "authority-mutating MCP tool {tool_name:?} cannot cross a read/export wall boundary (§30.4, BD-348)"
                ),
            );
            self.audit_refusal_call_at(
                tool_name,
                &args_digest,
                AccessAction::PublicExport,
                &r,
                now_ns,
            )?;
            return Err(r);
        }
        if let Some(bound_ns) = self.config.token_now_ns
            && bound_ns != now_ns
        {
            let r = Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "wall-crossing check now_ns disagrees with session token_now_ns",
            );
            self.audit_refusal_call_at(
                tool_name,
                &args_digest,
                AccessAction::PublicExport,
                &r,
                now_ns,
            )?;
            return Err(r);
        }

        let clearance = self.config.compiled_clearance();
        let t_pub_ns = if clearance.clearance.is_public() {
            if let (Some(cal), Some(issuer)) = (
                self.config.disclosure_calendar.as_ref(),
                self.config.disclosure_issuer.as_deref(),
            ) {
                if self.config.block_public_during_blackout && cal.in_blackout(issuer, now_ns) {
                    let r = Refusal::new(
                        RefusalCode::MnpiWall301,
                        format!(
                            "public MCP wall crossing for tool {tool_name:?} refused during active issuer blackout window (BD-348)"
                        ),
                    );
                    let (access_seq, access_event_id) = {
                        let mut guard = self.access_log.lock().map_err(|_| {
                            Refusal::new(
                                RefusalCode::NumericalCertificateFailed207,
                                "fmine-mcp access log lock poisoned",
                            )
                        })?;
                        let ev = guard.record(
                            now_ns,
                            &clearance,
                            AccessAction::PublicExport,
                            format!("ni-blackout:{}:{recipient_id}", tool.verb_path),
                            Vec::new(),
                            Vec::new(),
                            AccessDecision::Refused(RefusalCode::MnpiWall301),
                        );
                        (ev.seq, encode_digest_hex(&ev.event_digest))
                    };
                    self.push_audit_record(McpCallAuditRecord {
                        tool: tool_name.to_string(),
                        args_digest,
                        exit_code: i32::from(r.exit_code),
                        refusal_code: Some(r.code.to_string()),
                        access_event_id,
                        access_seq,
                    })?;
                    return Ok(NonInterferenceVerdict::Refused {
                        refusal: r,
                        audit: BoundaryCheckRecord {
                            verb: tool.verb_path.clone(),
                            recipient: recipient_id.to_string(),
                            clearance: "Public".to_string(),
                            t_pub_ns: cal.last_public_filing_ns(issuer, now_ns),
                            digest_full: None,
                            digest_purged: None,
                            verdict: "refused_blackout",
                            n_influencers: 0,
                        },
                    });
                }
                cal.last_public_filing_ns(issuer, now_ns)
            } else {
                None
            }
        } else {
            None
        };

        let ni_req = NonInterferenceRequest {
            verb: &tool.verb_path,
            determinism,
            recipient_id,
            clearance: &clearance,
            now_ns,
            t_pub_ns,
        };
        let (verdict, access_seq, access_event_id) = {
            let mut guard = self.access_log.lock().map_err(|_| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    "fmine-mcp access log lock poisoned",
                )
            })?;
            let verdict = check_wall_non_interference(store, &ni_req, &mut guard, eval);
            let (seq, ev_hex) = guard.events().last().map_or((0, String::new()), |e| {
                (e.seq, encode_digest_hex(&e.event_digest))
            });
            (verdict, seq, ev_hex)
        };
        let (exit_code, refusal_code) = match &verdict {
            NonInterferenceVerdict::Crosses { .. } => (0, None),
            NonInterferenceVerdict::Refused { refusal, .. } => {
                (i32::from(refusal.exit_code), Some(refusal.code.to_string()))
            }
        };
        self.push_audit_record(McpCallAuditRecord {
            tool: tool_name.to_string(),
            args_digest,
            exit_code,
            refusal_code,
            access_event_id,
            access_seq,
        })?;
        Ok(verdict)
    }

    fn record_access_event(
        &self,
        action: AccessAction,
        target_id: &str,
        decision: AccessDecision,
    ) -> Result<(u64, String), Refusal> {
        self.record_access_event_at(
            action,
            target_id,
            decision,
            self.config.token_now_ns.unwrap_or(0),
        )
    }

    fn record_access_event_at(
        &self,
        action: AccessAction,
        target_id: &str,
        decision: AccessDecision,
        timestamp_ns: i64,
    ) -> Result<(u64, String), Refusal> {
        let walls_touched: Vec<String> = self
            .config
            .workspace_data_label
            .walls()
            .map(|w| w.as_str().to_string())
            .collect();
        let ventures_touched: Vec<String> = self
            .config
            .workspace_data_label
            .ventures()
            .map(|v| v.as_str().to_string())
            .collect();
        let clearance = self.config.compiled_clearance();
        let mut guard = self.access_log.lock().map_err(|_| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "fmine-mcp access log lock poisoned",
            )
        })?;
        let ev = guard.record(
            timestamp_ns,
            &clearance,
            action,
            target_id,
            walls_touched,
            ventures_touched,
            decision,
        );
        Ok((ev.seq, encode_digest_hex(&ev.event_digest)))
    }

    fn push_audit_record(&self, record: McpCallAuditRecord) -> Result<(), Refusal> {
        let mut guard = self.call_audit.lock().map_err(|_| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "fmine-mcp call audit lock poisoned",
            )
        })?;
        guard.push(record);
        Ok(())
    }

    fn audit_refusal_call(
        &self,
        tool_name: &str,
        args_digest: &str,
        action: AccessAction,
        refusal: &Refusal,
    ) -> Result<(), Refusal> {
        self.audit_refusal_call_at(
            tool_name,
            args_digest,
            action,
            refusal,
            self.config.token_now_ns.unwrap_or(0),
        )
    }

    fn audit_refusal_call_at(
        &self,
        tool_name: &str,
        args_digest: &str,
        action: AccessAction,
        refusal: &Refusal,
        timestamp_ns: i64,
    ) -> Result<(), Refusal> {
        let rc = parse_refusal_code(refusal.code).unwrap_or(RefusalCode::OutsidePhysicalDomain109);
        let (access_seq, access_event_id) = self.record_access_event_at(
            action,
            tool_name,
            AccessDecision::Refused(rc),
            timestamp_ns,
        )?;
        self.push_audit_record(McpCallAuditRecord {
            tool: tool_name.to_string(),
            args_digest: args_digest.to_string(),
            exit_code: i32::from(refusal.exit_code),
            refusal_code: Some(refusal.code.to_string()),
            access_event_id,
            access_seq,
        })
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
        if let Some(ref raw_id) = id
            && !matches!(
                raw_id,
                JsonValue::Null | JsonValue::Int(_) | JsonValue::Number(_) | JsonValue::Str(_)
            )
        {
            return Some(to_canonical_json(&jsonrpc_error(
                JsonValue::Null,
                -32600,
                "JSON-RPC field \"id\" must be a string, number, or null",
                None,
            )));
        }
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
            "initialize" => self.handle_initialize(req_id, params),
            "ping" => self.handle_ping(req_id, params),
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

    /// Run a newline-delimited JSON-RPC 2.0 MCP loop over `(reader, writer)` with bounded per-line
    /// memory (`MAX_JSON_BYTES`) so oversized lines cannot exhaust memory before parsing.
    pub fn serve_stdio<R: BufRead, W: Write>(
        &self,
        mut reader: R,
        mut writer: W,
    ) -> Result<(), Refusal> {
        let mut buf = Vec::new();
        loop {
            match read_bounded_line(&mut reader, &mut buf, MAX_JSON_BYTES)? {
                BoundedLine::Eof => return Ok(()),
                BoundedLine::Oversized => {
                    let r = Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        format!("fmine-mcp stdin line exceeds MAX_JSON_BYTES ({MAX_JSON_BYTES})"),
                    );
                    let reply = to_canonical_json(&jsonrpc_error(
                        JsonValue::Null,
                        -32700,
                        &r.what,
                        Some(refusal_to_json(&r)),
                    ));
                    write_reply_line(&mut writer, &reply)?;
                }
                BoundedLine::Line => {
                    let line = match std::str::from_utf8(&buf) {
                        Ok(s) => s,
                        Err(_) => {
                            let r = Refusal::new(
                                RefusalCode::OutsidePhysicalDomain109,
                                "fmine-mcp stdin line is not valid UTF-8",
                            );
                            let reply = to_canonical_json(&jsonrpc_error(
                                JsonValue::Null,
                                -32700,
                                &r.what,
                                Some(refusal_to_json(&r)),
                            ));
                            write_reply_line(&mut writer, &reply)?;
                            continue;
                        }
                    };
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Some(reply) = self.handle_message(trimmed) {
                        write_reply_line(&mut writer, &reply)?;
                    }
                }
            }
        }
    }

    fn handle_initialize(&self, id: JsonValue, params: Option<&JsonValue>) -> JsonValue {
        if !matches!(params, None | Some(JsonValue::Null | JsonValue::Object(_))) {
            return jsonrpc_error(
                id,
                -32602,
                "initialize params must be a JSON object if provided",
                None,
            );
        }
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
                JsonValue::Str(match self.config.risk_17_decision_id.as_deref() {
                    Some(id) => format!(
                        "{MCP_NO_CLAIM} Exposure mode: {}. RISK-17 decision: {id}.",
                        self.config.exposure_mode.as_str()
                    ),
                    None => format!(
                        "{MCP_NO_CLAIM} Exposure mode: {}.",
                        self.config.exposure_mode.as_str()
                    ),
                }),
            ),
        ]);
        jsonrpc_ok(id, result)
    }

    fn handle_ping(&self, id: JsonValue, params: Option<&JsonValue>) -> JsonValue {
        if !matches!(params, None | Some(JsonValue::Null | JsonValue::Object(_))) {
            return jsonrpc_error(
                id,
                -32602,
                "ping params must be a JSON object if provided",
                None,
            );
        }
        jsonrpc_ok(id, JsonValue::object([]))
    }

    fn handle_tools_list(&self, id: JsonValue, params: Option<&JsonValue>) -> JsonValue {
        let params_obj = match params {
            None | Some(JsonValue::Null) => None,
            Some(JsonValue::Object(map)) => Some(map),
            Some(_) => {
                return jsonrpc_error(
                    id,
                    -32602,
                    "tools/list params must be a JSON object if provided",
                    None,
                );
            }
        };

        let mut effective_clusters = self.config.allowed_clusters.clone();
        if let Some(raw_cluster) = params_obj.and_then(|m| m.get("cluster"))
            && !matches!(raw_cluster, JsonValue::Null)
        {
            let Some(req_cluster) = raw_cluster.as_str().filter(|s| !s.trim().is_empty()) else {
                return jsonrpc_error(
                    id,
                    -32602,
                    "tools/list params.cluster must be a non-empty string",
                    None,
                );
            };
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

        let args_digest = compute_args_digest(name, &arguments);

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
            let (kind, verb) = self
                .catalog
                .tool_by_name(name)
                .map_or((ToolKind::Read, name), |t| (t.kind, t.verb_path.as_str()));
            let wall_action = if verb.starts_with("claim ") {
                AccessAction::ReadObject
            } else {
                AccessAction::Query
            };
            if let Err(lock_err) = self.audit_refusal_call(name, &args_digest, wall_action, &r) {
                return jsonrpc_ok(id, mcp_refusal_tool_result(kind, verb, &lock_err));
            }
            return jsonrpc_ok(id, mcp_refusal_tool_result(kind, verb, &r));
        }

        // 1b. Issuer disclosure blackout gate (BD-348) for Public sessions when enabled.
        if self.config.block_public_during_blackout
            && self.config.session_clearance.is_public()
            && let (Some(cal), Some(issuer), Some(now_ns)) = (
                self.config.disclosure_calendar.as_ref(),
                self.config.disclosure_issuer.as_deref(),
                self.config.token_now_ns,
            )
            && cal.in_blackout(issuer, now_ns)
        {
            let r = Refusal::new(
                RefusalCode::MnpiWall301,
                "public MCP session blocked during active issuer disclosure blackout window (BD-348)",
            );
            let (kind, verb) = self
                .catalog
                .tool_by_name(name)
                .map_or((ToolKind::Read, name), |t| (t.kind, t.verb_path.as_str()));
            if let Err(lock_err) =
                self.audit_refusal_call(name, &args_digest, AccessAction::PublicExport, &r)
            {
                return jsonrpc_ok(id, mcp_refusal_tool_result(kind, verb, &lock_err));
            }
            return jsonrpc_ok(id, mcp_refusal_tool_result(kind, verb, &r));
        }

        // 2. Look up tool and enforce cluster + exposure-mode boundaries BEFORE schema validation
        //    so forced calls to hidden `prepare_*` tools in ReadOnlyPilot never leak schema details.
        let Some(tool) = self.catalog.tool_by_name(name) else {
            let r = Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("unknown MCP tool {name:?}"),
            );
            if let Err(lock_err) =
                self.audit_refusal_call(name, &args_digest, AccessAction::Query, &r)
            {
                return jsonrpc_error(id, -32603, &lock_err.what, Some(refusal_to_json(&lock_err)));
            }
            return jsonrpc_error(id, -32602, &r.what, Some(refusal_to_json(&r)));
        };
        let access_action = if tool.verb_path.starts_with("claim ") {
            AccessAction::ReadObject
        } else {
            AccessAction::Query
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
            if let Err(lock_err) = self.audit_refusal_call(name, &args_digest, access_action, &r) {
                return jsonrpc_error(id, -32603, &lock_err.what, Some(refusal_to_json(&lock_err)));
            }
            return jsonrpc_error(id, -32602, &r.what, Some(refusal_to_json(&r)));
        }
        if tool.kind == ToolKind::Prepare
            && self.config.exposure_mode == ExposureMode::ReadOnlyPilot
        {
            let r = Refusal::new(
                RefusalCode::MissingHumanToken304,
                format!(
                    "tool {name:?} mutates authority and is blocked in read-only pilot mode (§30.4)"
                ),
            );
            if let Err(lock_err) = self.audit_refusal_call(name, &args_digest, access_action, &r) {
                return jsonrpc_ok(
                    id,
                    mcp_refusal_tool_result(tool.kind, &tool.verb_path, &lock_err),
                );
            }
            return jsonrpc_ok(id, mcp_refusal_tool_result(tool.kind, &tool.verb_path, &r));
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
                if let Err(lock_err) =
                    self.audit_refusal_call(name, &args_digest, access_action, &r)
                {
                    return jsonrpc_ok(
                        id,
                        mcp_refusal_tool_result(tool.kind, &tool.verb_path, &lock_err),
                    );
                }
                return jsonrpc_ok(id, mcp_refusal_tool_result(tool.kind, &tool.verb_path, &r));
            }
        }
        let args = match parse_args_field(&arguments) {
            Ok(v) => v,
            Err(r) => {
                if let Err(lock_err) =
                    self.audit_refusal_call(name, &args_digest, access_action, &r)
                {
                    return jsonrpc_ok(
                        id,
                        mcp_refusal_tool_result(tool.kind, &tool.verb_path, &lock_err),
                    );
                }
                return jsonrpc_ok(id, mcp_refusal_tool_result(tool.kind, &tool.verb_path, &r));
            }
        };

        // 3. Authority discipline (§30.3 & §30.4): agents NEVER write authority directly.
        if tool.kind == ToolKind::Prepare {
            if let Err(r) = validate_safe_cli_args(&args) {
                if let Err(lock_err) =
                    self.audit_refusal_call(name, &args_digest, access_action, &r)
                {
                    return jsonrpc_ok(
                        id,
                        mcp_refusal_tool_result(tool.kind, &tool.verb_path, &lock_err),
                    );
                }
                return jsonrpc_ok(id, mcp_refusal_tool_result(tool.kind, &tool.verb_path, &r));
            }
            let Some(idem) = arguments
                .get("idempotency_key")
                .and_then(JsonValue::as_str)
                .filter(|s| {
                    !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control)
                })
            else {
                let r = Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "prepare tool {name:?} requires a non-empty string idempotency_key (<= 256 bytes, no control chars; §30.2, §30.4)"
                    ),
                );
                if let Err(lock_err) =
                    self.audit_refusal_call(name, &args_digest, access_action, &r)
                {
                    return jsonrpc_ok(
                        id,
                        mcp_refusal_tool_result(tool.kind, &tool.verb_path, &lock_err),
                    );
                }
                return jsonrpc_ok(id, mcp_refusal_tool_result(tool.kind, &tool.verb_path, &r));
            };
            let rationale = match arguments.get("rationale") {
                None => "",
                Some(JsonValue::Str(s)) => s.as_str(),
                Some(_) => {
                    let r = Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        "prepare tool arguments.rationale must be a string",
                    );
                    if let Err(lock_err) =
                        self.audit_refusal_call(name, &args_digest, access_action, &r)
                    {
                        return jsonrpc_ok(
                            id,
                            mcp_refusal_tool_result(tool.kind, &tool.verb_path, &lock_err),
                        );
                    }
                    return jsonrpc_ok(id, mcp_refusal_tool_result(tool.kind, &tool.verb_path, &r));
                }
            };
            let (access_seq, access_event_id) =
                match self.record_access_event(access_action, name, AccessDecision::Allowed) {
                    Ok(ev) => ev,
                    Err(lock_err) => {
                        return jsonrpc_ok(
                            id,
                            mcp_refusal_tool_result(tool.kind, &tool.verb_path, &lock_err),
                        );
                    }
                };
            if let Err(lock_err) = self.push_audit_record(McpCallAuditRecord {
                tool: name.to_string(),
                args_digest,
                exit_code: 0,
                refusal_code: None,
                access_event_id,
                access_seq,
            }) {
                return jsonrpc_ok(
                    id,
                    mcp_refusal_tool_result(tool.kind, &tool.verb_path, &lock_err),
                );
            }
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

        // 4. Read-only tool: validate args, enforce pinned `--socket`, record pre-read AccessEvent
        //    (§31.1), invoke executor, enforce INV-002 & CATALOG refusal parity, and link any
        //    downstream refusal into AccessLog.
        if let Err(r) = validate_safe_cli_args(&args) {
            if let Err(lock_err) = self.audit_refusal_call(name, &args_digest, access_action, &r) {
                return jsonrpc_ok(
                    id,
                    mcp_refusal_tool_result(tool.kind, &tool.verb_path, &lock_err),
                );
            }
            return jsonrpc_ok(id, mcp_refusal_tool_result(tool.kind, &tool.verb_path, &r));
        }
        let requested_socket = match extract_requested_socket(&args) {
            Ok(sock) => sock,
            Err(r) => {
                if let Err(lock_err) =
                    self.audit_refusal_call(name, &args_digest, access_action, &r)
                {
                    return jsonrpc_ok(
                        id,
                        mcp_refusal_tool_result(tool.kind, &tool.verb_path, &lock_err),
                    );
                }
                return jsonrpc_ok(id, mcp_refusal_tool_result(tool.kind, &tool.verb_path, &r));
            }
        };
        if let Some(req_sock) = requested_socket
            && let Some(ref allowed) = self.config.allowed_fmined_socket
            && Path::new(req_sock) != allowed.as_path()
        {
            let r = Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "MCP tool --socket argument does not match this session's pinned allowed_fmined_socket",
            );
            if let Err(lock_err) = self.audit_refusal_call(name, &args_digest, access_action, &r) {
                return jsonrpc_ok(
                    id,
                    mcp_refusal_tool_result(tool.kind, &tool.verb_path, &lock_err),
                );
            }
            return jsonrpc_ok(id, mcp_refusal_tool_result(tool.kind, &tool.verb_path, &r));
        }
        let (pre_seq, pre_event_id) =
            match self.record_access_event(access_action, name, AccessDecision::Allowed) {
                Ok(ev) => ev,
                Err(lock_err) => {
                    return jsonrpc_ok(
                        id,
                        mcp_refusal_tool_result(tool.kind, &tool.verb_path, &lock_err),
                    );
                }
            };
        match self.executor.invoke_with_session(
            &tool.verb_path,
            &args,
            &self.config.workspace_root,
            self.config.clearance_token_path.as_deref(),
            self.config.token_now_ns,
        ) {
            Ok(out) => {
                if let Err(r) = validate_fmt_env_1_json(&out.envelope) {
                    if let Err(lock_err) =
                        self.audit_refusal_call(name, &args_digest, access_action, &r)
                    {
                        return jsonrpc_ok(
                            id,
                            mcp_refusal_tool_result(tool.kind, &tool.verb_path, &lock_err),
                        );
                    }
                    return jsonrpc_ok(id, mcp_refusal_tool_result(tool.kind, &tool.verb_path, &r));
                }
                let downstream_refusal = refusal_code_from_envelope(&out.envelope);
                let (record_seq, record_event_id, refusal_str) = if let Some(rc) =
                    downstream_refusal
                {
                    match self.record_access_event(access_action, name, AccessDecision::Refused(rc))
                    {
                        Ok((seq, ev_id)) => (seq, ev_id, Some(rc.as_str().to_string())),
                        Err(lock_err) => {
                            return jsonrpc_ok(
                                id,
                                mcp_refusal_tool_result(tool.kind, &tool.verb_path, &lock_err),
                            );
                        }
                    }
                } else {
                    (pre_seq, pre_event_id, None)
                };
                if let Err(lock_err) = self.push_audit_record(McpCallAuditRecord {
                    tool: name.to_string(),
                    args_digest,
                    exit_code: out.exit_code,
                    refusal_code: refusal_str,
                    access_event_id: record_event_id,
                    access_seq: record_seq,
                }) {
                    return jsonrpc_ok(
                        id,
                        mcp_refusal_tool_result(tool.kind, &tool.verb_path, &lock_err),
                    );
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
            Err(r) => {
                if let Err(lock_err) =
                    self.audit_refusal_call(name, &args_digest, access_action, &r)
                {
                    return jsonrpc_ok(
                        id,
                        mcp_refusal_tool_result(tool.kind, &tool.verb_path, &lock_err),
                    );
                }
                jsonrpc_ok(id, mcp_refusal_tool_result(tool.kind, &tool.verb_path, &r))
            }
        }
    }
}

fn extract_requested_socket(args: &[String]) -> Result<Option<&str>, Refusal> {
    let mut found: Option<&str> = None;
    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--socket" {
            let Some(val) = args
                .get(i + 1)
                .map(String::as_str)
                .filter(|s| !s.is_empty())
            else {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    "MCP tool argument --socket requires a non-empty socket path",
                ));
            };
            if found.replace(val).is_some() {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    "MCP tool argument --socket may be supplied at most once",
                ));
            }
            i += 2;
        } else if let Some(val) = arg.strip_prefix("--socket=") {
            if val.is_empty() {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    "MCP tool argument --socket= requires a non-empty socket path",
                ));
            }
            if found.replace(val).is_some() {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    "MCP tool argument --socket may be supplied at most once",
                ));
            }
            i += 1;
        } else {
            i += 1;
        }
    }
    Ok(found)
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

enum BoundedLine {
    Eof,
    Line,
    Oversized,
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> Result<BoundedLine, Refusal> {
    buf.clear();
    let mut oversized = false;
    let mut saw_any = false;
    loop {
        let avail = reader.fill_buf().map_err(|e| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("fmine-mcp stdin read failed: {e}"),
            )
        })?;
        if avail.is_empty() {
            if !saw_any {
                return Ok(BoundedLine::Eof);
            }
            return Ok(if oversized {
                BoundedLine::Oversized
            } else {
                BoundedLine::Line
            });
        }
        saw_any = true;
        let (chunk, consumed, done) = match avail.iter().position(|&b| b == b'\n') {
            Some(pos) => (&avail[..pos], pos + 1, true),
            None => (avail, avail.len(), false),
        };
        if !oversized {
            if buf.len().saturating_add(chunk.len()) > max_bytes {
                oversized = true;
                buf.clear();
            } else {
                buf.extend_from_slice(chunk);
            }
        }
        reader.consume(consumed);
        if done {
            return Ok(if oversized {
                BoundedLine::Oversized
            } else {
                BoundedLine::Line
            });
        }
    }
}

fn write_reply_line<W: Write>(writer: &mut W, reply: &str) -> Result<(), Refusal> {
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
    })
}

fn mcp_refusal_tool_result(kind: ToolKind, verb: &str, r: &Refusal) -> JsonValue {
    let mut map = BTreeMap::new();
    let schema_ver = match kind {
        ToolKind::Read => "fmine.env.v1",
        ToolKind::Prepare => "fmine.mcp.prepare.v1",
    };
    map.insert(
        "schema_version".to_string(),
        JsonValue::Str(schema_ver.to_string()),
    );
    map.insert("verb".to_string(), JsonValue::Str(verb.to_string()));
    map.insert("status".to_string(), JsonValue::Str("refused".to_string()));
    map.insert(
        "exit_code".to_string(),
        JsonValue::Int(i64::from(r.exit_code)),
    );
    map.insert("flags".to_string(), inv002_flags_false_json());
    map.insert(
        "no_claim".to_string(),
        JsonValue::Str(MCP_NO_CLAIM.to_string()),
    );
    map.insert("refusal".to_string(), refusal_to_json(r));
    if kind == ToolKind::Prepare {
        map.insert(
            "requires_human_authority_token".to_string(),
            JsonValue::Bool(true),
        );
    }
    let env = JsonValue::Object(map);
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

fn compute_args_digest(tool_name: &str, arguments: &BTreeMap<String, JsonValue>) -> String {
    let mut enc = Encoder::new_frame(*b"MCCA", 1);
    enc.put_str(tool_name);
    let canonical = to_canonical_json(&JsonValue::Object(arguments.clone()));
    enc.put_str(&canonical);
    blake3_hash(&enc.finish()).to_hex()
}

fn is_valid_risk_17_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.trim() == id && !id.chars().any(char::is_control)
}

fn is_mutating_scope(scope: &str) -> bool {
    let lower = scope.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "write"
            | "admin"
            | "authority_write"
            | "post"
            | "commit"
            | "mutate"
            | "approve"
            | "release"
    ) || lower.starts_with("write:")
        || lower.starts_with("admin:")
        || lower.starts_with("authority:")
}

fn encode_digest_hex(bytes: &[u8; 32]) -> String {
    let mut out = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn parse_refusal_code(code: &str) -> Option<RefusalCode> {
    RefusalCode::ALL
        .iter()
        .copied()
        .find(|rc| rc.as_str() == code)
}

fn refusal_code_from_envelope(envelope: &JsonValue) -> Option<RefusalCode> {
    let code = envelope
        .get("refusal")
        .and_then(|r| r.get("code"))
        .and_then(JsonValue::as_str)?;
    parse_refusal_code(code)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn subprocess_executor_forwards_server_fmined_bin_for_doctor_socket_without_clearance_token() {
        let exec = SubprocessFmineExecutor::new(PathBuf::from("/opt/bin/fmine"))
            .with_fmined_bin(PathBuf::from("/opt/bin/fmined"));
        let ws = Path::new("/ws");
        let tok = Path::new("/run/token.mac");

        let doctor_argv = exec
            .build_argv(
                "doctor",
                &["--socket".into(), "/run/fmined.sock".into()],
                ws,
                Some(tok),
                Some(42),
            )
            .expect("doctor socket argv");
        assert!(doctor_argv.contains(&OsString::from("--fmined-bin")));
        assert!(doctor_argv.contains(&OsString::from("/opt/bin/fmined")));
        assert!(
            !doctor_argv.contains(&OsString::from("--clearance-token")),
            "doctor must not receive claim-trace clearance flags"
        );

        let plain_doctor = exec
            .build_argv("doctor", &[], ws, Some(tok), Some(42))
            .expect("plain doctor argv");
        assert!(
            !plain_doctor.contains(&OsString::from("--fmined-bin")),
            "plain doctor without --socket must not receive --fmined-bin"
        );

        // Caller-supplied --fmined-bin stays refused.
        let err = exec
            .build_argv(
                "doctor",
                &[
                    "--socket".into(),
                    "/run/fmined.sock".into(),
                    "--fmined-bin".into(),
                    "/bin/sh".into(),
                ],
                ws,
                None,
                None,
            )
            .expect_err("caller --fmined-bin must refuse");
        assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.as_str());
    }
}
