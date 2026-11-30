//! FrankenMining Model Context Protocol (MCP) adapter, task clusters (`<= 7` tools per cluster),
//! read-mostly / `prepare_*` agent guard, `INV-002` envelope verifier, and `INT-FMCP-001` parity
//! gate (`BD-244`, `PO-ADIT-1`, `PO-ADIT-2`, plan §30.2–§30.4).
//! Determinism: BitwisePortable

pub mod catalog;
pub mod json;
pub mod parity;
pub mod server;

pub use catalog::{
    ExposureMode, MAX_CLUSTER_TOOLS, McpCatalog, McpCluster, McpToolAnnotations, McpToolSpec,
    ToolKind, VerbRow, load_workspace_mcp_catalog, parse_verbs_registry, project_mcp_catalog,
};
pub use json::{
    JsonValue, MAX_JSON_BYTES, MAX_JSON_DEPTH, escape_json_str, parse_json, to_canonical_json,
};
pub use parity::{ParityReport, ParityViolation, verify_mcp_parity, verify_workspace_mcp_parity};
pub use server::{
    MCP_NO_CLAIM, MCP_PROTOCOL_VERSION, McpCallAuditRecord, McpServer, McpServerConfig,
    SubprocessFmineExecutor, ToolExecutor, ToolInvocationOutput, validate_fmt_env_1_json,
    validate_safe_cli_args,
};
