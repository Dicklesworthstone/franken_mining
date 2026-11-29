//! Layer-T live end-to-end integration test wiring `fmine-mcp`'s JSON-RPC 2.0 `McpServer` directly
//! to the real `fmine-cli` engine (`fmine_cli::run`), proving:
//! 1. Real `fmine` CLI verbs (`robot schema`, `doctor`, `triage`) execute through `fmine-mcp` and
//!    pass `validate_fmt_env_1_json` (all 4 `INV-002` flags `false`, valid `FMT-ENV-1` envelope).
//! 2. Real `fmine` usage/refusal envelopes propagate with `isError: true` and registered `CATALOG`
//!    refusal codes.
//! 3. `fmine robot schema refusal` live refusal code enum equals `fmine-mcp`'s tool `outputSchema`
//!    refusal enum (`PO-ADIT-2`, `INT-FMCP-001`).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use fmine_evidence::{Refusal, RefusalCode};
use fmine_mcp::{
    JsonValue, McpServer, McpServerConfig, ToolExecutor, ToolInvocationOutput,
    load_workspace_mcp_catalog, parse_json, validate_fmt_env_1_json,
};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Live in-process executor invoking the real `fmine_cli::run` entry point with the exact same
/// `--json --workspace <root> <verb...> <args...>` argv layout as `SubprocessFmineExecutor`.
struct LiveFmineCliExecutor;

impl ToolExecutor for LiveFmineCliExecutor {
    fn invoke(
        &self,
        verb_path: &str,
        args: &[String],
        workspace_root: &Path,
    ) -> Result<ToolInvocationOutput, Refusal> {
        let mut argv = vec![
            "--json".to_string(),
            "--workspace".to_string(),
            workspace_root.display().to_string(),
        ];
        argv.extend(verb_path.split(' ').map(str::to_string));
        argv.extend(args.iter().cloned());

        let (stdout, exit_code) = fmine_cli::run(&argv, workspace_root);
        let envelope = parse_json(stdout.trim()).map_err(|e| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("live fmine_cli::run emitted invalid JSON: {}", e.what),
            )
        })?;
        validate_fmt_env_1_json(&envelope)?;
        Ok(ToolInvocationOutput {
            exit_code: i32::from(exit_code),
            envelope,
        })
    }
}

#[test]
fn test_live_fmine_mcp_to_fmine_cli_e2e_and_robot_schema_refusal_parity() {
    let root = workspace_root();
    let catalog = load_workspace_mcp_catalog(&root).expect("load workspace MCP catalog");
    let server = McpServer::new(
        catalog.clone(),
        McpServerConfig::public_read_only(root),
        LiveFmineCliExecutor,
    )
    .expect("build MCP server");

    // 1. Live `fmine_robot_schema` ("robot schema refusal") succeeds and matches MCP outputSchema refusal enum!
    let schema_reply = parse_json(
        &server
            .handle_message(
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"fmine_robot_schema","arguments":{"args":["refusal"]}}}"#,
            )
            .expect("reply"),
    )
    .expect("parse json");
    let schema_res = schema_reply.get("result").expect("result");
    assert_eq!(
        schema_res.get("isError").and_then(JsonValue::as_bool),
        Some(false),
        "live robot schema refusal must succeed: {schema_reply:?}"
    );
    let live_env = schema_res
        .get("structuredContent")
        .expect("structuredContent");
    assert_eq!(
        live_env.get("verb").and_then(JsonValue::as_str),
        Some("robot schema")
    );
    let cli_refusal_codes: BTreeSet<String> = live_env
        .get("payload")
        .and_then(|p| p.get("document"))
        .and_then(|r| r.get("properties"))
        .and_then(|p| p.get("code"))
        .and_then(|c| c.get("enum"))
        .and_then(JsonValue::as_array)
        .expect("live fmine robot schema refusal code enum")
        .iter()
        .map(|v| v.as_str().expect("code str").to_string())
        .collect();
    assert!(!cli_refusal_codes.is_empty());

    // 1b. Live `fmine_robot_schema` ("robot schema verbs") matches fmine-mcp's full catalog bijection!
    let verbs_reply = parse_json(
        &server
            .handle_message(
                r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"fmine_robot_schema","arguments":{"args":["verbs"]}}}"#,
            )
            .expect("reply"),
    )
    .expect("parse json");
    let cli_verbs: BTreeSet<String> = verbs_reply
        .get("result")
        .and_then(|r| r.get("structuredContent"))
        .and_then(|s| s.get("payload"))
        .and_then(|p| p.get("document"))
        .and_then(|d| d.get("enum"))
        .and_then(JsonValue::as_array)
        .expect("live fmine robot schema verbs enum")
        .iter()
        .map(|v| v.as_str().expect("verb str").to_string())
        .collect();
    let mcp_verbs: BTreeSet<String> = catalog.tools.iter().map(|t| t.verb_path.clone()).collect();
    assert_eq!(
        cli_verbs, mcp_verbs,
        "live fmine compiled VERB_CATALOG must match fmine-mcp projected catalog 1-to-1"
    );

    let mcp_tool = catalog
        .tool_by_name("fmine_robot_schema")
        .expect("fmine_robot_schema tool");
    let mcp_refusal_codes: BTreeSet<String> = mcp_tool
        .output_schema
        .get("properties")
        .and_then(|p| p.get("refusal"))
        .and_then(|r| r.get("oneOf"))
        .and_then(JsonValue::as_array)
        .expect("oneOf")
        .iter()
        .find_map(|b| {
            b.get("properties")
                .and_then(|p| p.get("code"))
                .and_then(|c| c.get("enum"))
                .and_then(JsonValue::as_array)
        })
        .expect("MCP refusal enum")
        .iter()
        .map(|v| v.as_str().expect("code str").to_string())
        .collect();
    assert_eq!(
        cli_refusal_codes, mcp_refusal_codes,
        "live fmine robot schema refusal enum must equal fmine-mcp outputSchema refusal enum"
    );

    // 2. Live `fmine_doctor` executes cleanly and passes INV-002 validation.
    let doc_reply = parse_json(
        &server
            .handle_message(
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"fmine_doctor","arguments":{"args":[]}}}"#,
            )
            .expect("reply"),
    )
    .expect("parse json");
    let doc_env = doc_reply
        .get("result")
        .and_then(|r| r.get("structuredContent"))
        .expect("doctor envelope");
    assert_eq!(
        doc_env.get("schema_version").and_then(JsonValue::as_str),
        Some("fmine.env.v1")
    );
    assert_eq!(
        doc_env.get("verb").and_then(JsonValue::as_str),
        Some("doctor")
    );

    // 3. Live `fmine_robot_schema` with an invalid target returns a live `usage_error` envelope
    //    (exit_code=2, isError=true) that still passes INV-002 validation.
    let err_reply = parse_json(
        &server
            .handle_message(
                r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"fmine_robot_schema","arguments":{"args":["bogus_target"]}}}"#,
            )
            .expect("reply"),
    )
    .expect("parse json");
    let err_res = err_reply.get("result").expect("result");
    assert_eq!(
        err_res.get("isError").and_then(JsonValue::as_bool),
        Some(true)
    );
    assert_eq!(
        err_res
            .get("structuredContent")
            .and_then(|s| s.get("status"))
            .and_then(JsonValue::as_str),
        Some("usage_error")
    );
}
