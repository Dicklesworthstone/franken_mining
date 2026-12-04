//! `BD-244` (`INT-FMCP-001`, `PO-ADIT-1`, `PO-ADIT-2`) parity gate, `<= 7`-tool cluster cap,
//! planted drift mutants, stdio JSON-RPC 2.0 protocol, `prepare_*` authority guard, `INV-002`
//! enforcement, `INV-007` wall clearance, and live `fmine-mcp` binary tests.

use std::collections::BTreeSet;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use fmine_claim::{Confidentiality, LabelRegistry};
use fmine_evidence::{CATALOG, Refusal, RefusalCode};
use fmine_mcp::catalog::VERBS_REGISTRY_REL_PATH;
use fmine_mcp::{
    ExposureMode, JsonValue, MAX_CLUSTER_TOOLS, MAX_JSON_BYTES, MAX_JSON_DEPTH, McpServer,
    McpServerConfig, SubprocessFmineExecutor, ToolExecutor, ToolInvocationOutput, ToolKind,
    load_workspace_mcp_catalog, parse_json, parse_verbs_registry, project_mcp_catalog,
    to_canonical_json, validate_fmt_env_1_json, verify_mcp_parity, verify_workspace_mcp_parity,
};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct StubExecutor {
    calls: AtomicUsize,
    mode: StubMode,
}

enum StubMode {
    ValidOk,
    PoisonInv002True,
    PoisonUnregisteredRefusal,
}

impl StubExecutor {
    fn new(mode: StubMode) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            mode,
        }
    }

    fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl ToolExecutor for StubExecutor {
    fn invoke(
        &self,
        verb_path: &str,
        args: &[String],
        _workspace_root: &Path,
    ) -> Result<ToolInvocationOutput, Refusal> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let env = match self.mode {
            StubMode::ValidOk => JsonValue::object([
                ("schema_version", JsonValue::Str("fmine.env.v1".to_string())),
                ("verb", JsonValue::Str(verb_path.to_string())),
                ("status", JsonValue::Str("ok".to_string())),
                ("exit_code", JsonValue::Int(0)),
                (
                    "flags",
                    JsonValue::object([
                        ("reserve_disclosure_claim", JsonValue::Bool(false)),
                        ("execution_authorized", JsonValue::Bool(false)),
                        ("geotechnical_signoff", JsonValue::Bool(false)),
                        ("regulatory_compliance_claim", JsonValue::Bool(false)),
                    ]),
                ),
                (
                    "payload",
                    JsonValue::object([(
                        "echo_args",
                        JsonValue::Array(args.iter().cloned().map(JsonValue::Str).collect()),
                    )]),
                ),
                ("refusal", JsonValue::Null),
            ]),
            StubMode::PoisonInv002True => JsonValue::object([
                ("schema_version", JsonValue::Str("fmine.env.v1".to_string())),
                ("verb", JsonValue::Str(verb_path.to_string())),
                ("status", JsonValue::Str("ok".to_string())),
                ("exit_code", JsonValue::Int(0)),
                (
                    "flags",
                    JsonValue::object([
                        ("reserve_disclosure_claim", JsonValue::Bool(false)),
                        ("execution_authorized", JsonValue::Bool(true)),
                        ("geotechnical_signoff", JsonValue::Bool(false)),
                        ("regulatory_compliance_claim", JsonValue::Bool(false)),
                    ]),
                ),
                ("refusal", JsonValue::Null),
            ]),
            StubMode::PoisonUnregisteredRefusal => JsonValue::object([
                ("schema_version", JsonValue::Str("fmine.env.v1".to_string())),
                ("verb", JsonValue::Str(verb_path.to_string())),
                ("status", JsonValue::Str("refused".to_string())),
                ("exit_code", JsonValue::Int(3)),
                (
                    "flags",
                    JsonValue::object([
                        ("reserve_disclosure_claim", JsonValue::Bool(false)),
                        ("execution_authorized", JsonValue::Bool(false)),
                        ("geotechnical_signoff", JsonValue::Bool(false)),
                        ("regulatory_compliance_claim", JsonValue::Bool(false)),
                    ]),
                ),
                (
                    "refusal",
                    JsonValue::object([
                        ("code", JsonValue::Str(["FMINE", "REF", "999"].join("-"))),
                        ("exit_code", JsonValue::Int(3)),
                        ("what", JsonValue::Str("fake code".to_string())),
                        ("fix", JsonValue::Str("none".to_string())),
                    ]),
                ),
            ]),
        };
        Ok(ToolInvocationOutput {
            exit_code: 0,
            envelope: env,
        })
    }
}

#[test]
fn test_int_fmcp_001_workspace_verbs_parity_and_seven_tool_clusters() {
    let root = workspace_root();
    let report = verify_workspace_mcp_parity(&root).expect("verify workspace MCP parity");
    report
        .require_passed()
        .expect("INT-FMCP-001 parity gate must pass on live registries/verbs.toml");

    assert!(report.passed);
    assert!(report.violations.is_empty());
    assert!(report.verb_count >= 100, "expected >=100 registered verbs");
    assert_eq!(report.verb_count, report.tool_count);
    assert!(
        report.max_cluster_size >= 1 && report.max_cluster_size <= MAX_CLUSTER_TOOLS,
        "every cluster must stay <= {MAX_CLUSTER_TOOLS}, saw {}",
        report.max_cluster_size
    );
    assert_eq!(report.refusal_code_count, CATALOG.len());
    assert_eq!(
        report.read_only_tool_count + report.prepare_tool_count,
        report.tool_count
    );

    let cat1 = load_workspace_mcp_catalog(&root).expect("catalog 1");
    let cat2 = load_workspace_mcp_catalog(&root).expect("catalog 2");
    assert_eq!(cat1.catalog_digest, cat2.catalog_digest);
    let rep2 = verify_workspace_mcp_parity(&root).expect("parity 2");
    assert_eq!(report.parity_digest, rep2.parity_digest);

    // Every cluster satisfies 1 <= len <= 7 and read_only_view contains zero Prepare tools.
    for cluster in &cat1.clusters {
        assert!(
            (1..=MAX_CLUSTER_TOOLS).contains(&cluster.tool_names.len()),
            "cluster {} has {} tools (max {})",
            cluster.name,
            cluster.tool_names.len(),
            MAX_CLUSTER_TOOLS
        );
    }
    let ro = cat1.read_only_view();
    assert_eq!(ro.tools.len(), report.read_only_tool_count);
    assert!(
        ro.tools
            .iter()
            .all(|t| t.kind == ToolKind::Read && !t.mutates_authority)
    );
}

#[test]
fn test_int_fmcp_001_planted_mutants_all_fail_parity_gate() {
    let root = workspace_root();
    let reg_text =
        std::fs::read_to_string(root.join(VERBS_REGISTRY_REL_PATH)).expect("read verbs.toml");
    let rows = parse_verbs_registry(&reg_text).expect("parse verbs.toml");
    let base_catalog = project_mcp_catalog(reg_text.as_bytes(), &rows).expect("project catalog");
    let refusal_codes: Vec<&str> = CATALOG.iter().map(|s| s.code).collect();

    // Mutant 1: dropped verb from MCP catalog.
    let mut m1 = base_catalog.clone();
    let dropped = m1.tools.pop().expect("non-empty tools");
    let r1 = verify_mcp_parity(reg_text.as_bytes(), &rows, &m1, &refusal_codes);
    assert!(!r1.passed);
    assert!(
        r1.violations.iter().any(|v| v.subject == dropped.verb_path),
        "mutant 1 must flag dropped verb"
    );
    assert_eq!(
        r1.require_passed().expect_err("mutant 1 refuses").code,
        RefusalCode::NumericalCertificateFailed207.as_str()
    );

    // Mutant 2: ghost tool referencing an unregistered verb.
    let mut m2 = base_catalog.clone();
    let mut ghost = m2.tools[0].clone();
    ghost.tool_name = "fmine_ghost_verb".to_string();
    ghost.verb_path = "ghost verb".to_string();
    m2.tools.push(ghost);
    let r2 = verify_mcp_parity(reg_text.as_bytes(), &rows, &m2, &refusal_codes);
    assert!(!r2.passed);
    assert!(
        r2.violations
            .iter()
            .any(|v| v.detail.contains("ghost MCP tool")),
        "mutant 2 must flag ghost tool"
    );

    // Mutant 3: cluster exceeds MAX_CLUSTER_TOOLS (8 > 7).
    let mut m3 = base_catalog.clone();
    let extra_tool = m3.tools[0].tool_name.clone();
    let big_cluster = m3
        .clusters
        .iter_mut()
        .find(|c| c.tool_names.len() == MAX_CLUSTER_TOOLS)
        .expect("workspace has a 7-tool cluster");
    big_cluster.tool_names.push(extra_tool);
    let r3 = verify_mcp_parity(reg_text.as_bytes(), &rows, &m3, &refusal_codes);
    assert!(!r3.passed);
    assert!(
        r3.violations
            .iter()
            .any(|v| v.detail.contains("outside 1..=7")),
        "mutant 3 must flag >7-tool cluster"
    );

    // Mutant 4: mutates_authority=true verb stripped of prepare_ prefix & marked readOnlyHint=true.
    let mut m4 = base_catalog.clone();
    let mut_tool = m4
        .tools
        .iter_mut()
        .find(|t| t.mutates_authority)
        .expect("workspace has mutating verbs");
    mut_tool.tool_name = mut_tool
        .tool_name
        .trim_start_matches("prepare_")
        .to_string();
    mut_tool.kind = ToolKind::Read;
    mut_tool.requires_human_authority_token = false;
    mut_tool.annotations.read_only_hint = true;
    let r4 = verify_mcp_parity(reg_text.as_bytes(), &rows, &m4, &refusal_codes);
    assert!(!r4.passed);
    assert!(
        r4.violations
            .iter()
            .any(|v| v.detail.contains("prepare_fmine_")),
        "mutant 4 must flag non-prepare mutating tool"
    );

    // Mutant 5: PO-ADIT-1 INV-002 flag flipped const: true.
    let mut m5 = base_catalog.clone();
    if let JsonValue::Object(ref mut props) = m5.tools[0].output_schema
        && let Some(JsonValue::Object(top_props)) = props.get_mut("properties")
        && let Some(JsonValue::Object(flags_obj)) = top_props.get_mut("flags")
        && let Some(JsonValue::Object(flag_props)) = flags_obj.get_mut("properties")
    {
        flag_props.insert(
            "execution_authorized".to_string(),
            JsonValue::object([("const", JsonValue::Bool(true))]),
        );
    }
    let r5 = verify_mcp_parity(reg_text.as_bytes(), &rows, &m5, &refusal_codes);
    assert!(!r5.passed);
    assert!(
        r5.violations.iter().any(|v| v.rule == "PO-ADIT-1"),
        "mutant 5 must flag PO-ADIT-1 INV-002 breach"
    );

    // Mutant 6: refusal enum missing one registered code.
    let mut short_refusals = refusal_codes.clone();
    short_refusals.pop();
    let r6 = verify_mcp_parity(reg_text.as_bytes(), &rows, &base_catalog, &short_refusals);
    assert!(!r6.passed);
    assert!(
        r6.violations
            .iter()
            .any(|v| v.detail.contains("refusal enum drift")),
        "mutant 6 must flag refusal code drift"
    );

    // Mutant 7: cluster subsystem disagrees with member tool subsystem.
    let mut m7 = base_catalog.clone();
    m7.clusters[0].subsystem = "Testpit".to_string();
    let r7 = verify_mcp_parity(reg_text.as_bytes(), &rows, &m7, &refusal_codes);
    assert!(!r7.passed);
    assert!(
        r7.violations
            .iter()
            .any(|v| v.detail.contains("disagrees with cluster")),
        "mutant 7 must flag cluster/tool subsystem mismatch"
    );

    // Mutant 8: outputSchema schema_version.const drifted on a Prepare tool.
    let mut m8 = base_catalog.clone();
    let prep_tool = m8
        .tools
        .iter_mut()
        .find(|t| t.kind == ToolKind::Prepare)
        .expect("workspace has prepare tools");
    if let JsonValue::Object(ref mut props) = prep_tool.output_schema
        && let Some(JsonValue::Object(top_props)) = props.get_mut("properties")
    {
        top_props.insert(
            "schema_version".to_string(),
            JsonValue::object([("const", JsonValue::Str("fmine.env.v1".to_string()))]),
        );
    }
    let r8 = verify_mcp_parity(reg_text.as_bytes(), &rows, &m8, &refusal_codes);
    assert!(!r8.passed);
    assert!(
        r8.violations
            .iter()
            .any(|v| v.detail.contains("schema_version.const")),
        "mutant 8 must flag outputSchema schema_version.const drift"
    );
}

#[test]
fn test_dynamic_overflow_clustering_for_large_future_subsystem() {
    let mut doc = String::from("schema_version = 1\n");
    for i in 1..=16usize {
        doc.push_str(&format!(
            "\n[[verb]]\npath = \"strata krige-{i}\"\nsubsystem = \"Strata\"\nmutates_authority = false\ndescription = \"Synthetic Strata verb {i}\"\n"
        ));
    }
    let rows = parse_verbs_registry(&doc).expect("parse 16-verb synthetic registry");
    let cat = project_mcp_catalog(doc.as_bytes(), &rows).expect("project synthetic");
    assert_eq!(cat.clusters.len(), 3);
    assert_eq!(cat.clusters[0].tool_names.len(), 7);
    assert_eq!(cat.clusters[1].tool_names.len(), 7);
    assert_eq!(cat.clusters[2].tool_names.len(), 2);

    let refusal_codes: Vec<&str> = CATALOG.iter().map(|s| s.code).collect();
    let report = verify_mcp_parity(doc.as_bytes(), &rows, &cat, &refusal_codes);
    report
        .require_passed()
        .expect("dynamic overflow clustering passes parity");
}

#[test]
fn test_mcp_stdio_jsonrpc_protocol_prepare_guard_wall_clearance_and_inv002_enforcement() {
    let root = workspace_root();
    let catalog = load_workspace_mcp_catalog(&root).expect("load workspace catalog");

    // DESIGN (BD-244): catalog growth can split clusters. Scope the session by the two tested tools.
    let doctor_cluster = &catalog
        .tool_by_name("fmine_doctor")
        .expect("doctor tool")
        .cluster;
    let assurance_cluster = &catalog
        .tool_by_name("prepare_fmine_assure_public")
        .expect("assurance prepare tool")
        .cluster;
    let allowed = BTreeSet::from([doctor_cluster.clone(), assurance_cluster.clone()]);
    assert_eq!(allowed.len(), 2);
    let cfg = McpServerConfig {
        workspace_root: root.clone(),
        exposure_mode: ExposureMode::FullPrepare,
        allowed_clusters: Some(allowed.clone()),
        session_clearance: Confidentiality::public(),
        workspace_data_label: Confidentiality::public(),
        ..McpServerConfig::public_read_only(root.clone())
    };
    let exec = StubExecutor::new(StubMode::ValidOk);
    let server = McpServer::new(catalog.clone(), cfg, exec).expect("server");

    let list_request = format!(
        r#"{{"jsonrpc":"2.0","id":3,"method":"tools/list","params":{{"cluster":{}}}}}"#,
        to_canonical_json(&JsonValue::Str(doctor_cluster.clone())),
    );
    let script = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#,
        &list_request,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"fmine_doctor","arguments":{"args":[]}}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"fmine_doctor","arguments":{"args":["--output","/tmp/evil"]}}}"#,
        r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"prepare_fmine_assure_public","arguments":{"args":["--issuer","barrick"]}}}"#,
        r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"prepare_fmine_assure_public","arguments":{"idempotency_key":"idem-001","rationale":"M0 review","args":["--issuer","barrick"]}}}"#,
        "",
    ].join("\n");
    let mut out_buf = Vec::new();
    server
        .serve_stdio(Cursor::new(script.as_bytes()), &mut out_buf)
        .expect("serve_stdio");
    let out_str = String::from_utf8(out_buf).expect("utf8 replies");
    let replies: Vec<JsonValue> = out_str
        .lines()
        .map(|l| parse_json(l).expect("valid json reply"))
        .collect();
    // 8 input lines minus 1 notification = 7 replies.
    assert_eq!(replies.len(), 7);

    // id 1: initialize
    assert_eq!(
        replies[0]
            .get("result")
            .and_then(|r| r.get("serverInfo"))
            .and_then(|s| s.get("name"))
            .and_then(JsonValue::as_str),
        Some("fmine-mcp")
    );
    // id 2: ping
    assert_eq!(replies[1].get("id").and_then(JsonValue::as_i64), Some(2));
    // id 3: the doctor cluster has <= 7 tools and contains the named read-only tool.
    let adit_tools = replies[2]
        .get("result")
        .and_then(|r| r.get("tools"))
        .and_then(JsonValue::as_array)
        .expect("tools array");
    assert!((1..=MAX_CLUSTER_TOOLS).contains(&adit_tools.len()));
    assert!(
        adit_tools
            .iter()
            .any(|tool| tool.get("name").and_then(JsonValue::as_str) == Some("fmine_doctor"))
    );
    // id 4: read-only fmine_doctor succeeds
    assert_eq!(
        replies[3]
            .get("result")
            .and_then(|r| r.get("isError"))
            .and_then(JsonValue::as_bool),
        Some(false)
    );
    // id 5: --output override refused with FMINE-REF-109
    assert_eq!(
        replies[4]
            .get("result")
            .and_then(|r| r.get("structuredContent"))
            .and_then(|s| s.get("refusal"))
            .and_then(|r| r.get("code"))
            .and_then(JsonValue::as_str),
        Some(RefusalCode::OutsidePhysicalDomain109.as_str())
    );
    // id 6: prepare_fmine_assure_public without idempotency_key refused with FMINE-REF-109
    assert_eq!(
        replies[5]
            .get("result")
            .and_then(|r| r.get("structuredContent"))
            .and_then(|s| s.get("refusal"))
            .and_then(|r| r.get("code"))
            .and_then(JsonValue::as_str),
        Some(RefusalCode::OutsidePhysicalDomain109.as_str())
    );
    // id 7: prepare_fmine_assure_public with idempotency_key returns AgentUpload REVIEW_REQUIRED draft
    let draft = replies[6]
        .get("result")
        .and_then(|r| r.get("structuredContent"))
        .expect("prepare draft");
    assert_eq!(
        draft.get("schema_version").and_then(JsonValue::as_str),
        Some("fmine.mcp.prepare.v1")
    );
    assert_eq!(
        draft
            .get("requires_human_authority_token")
            .and_then(JsonValue::as_bool),
        Some(true)
    );
    assert_eq!(
        draft.get("evidence_class").and_then(JsonValue::as_str),
        Some("AgentUpload")
    );
    // Crucial security proof: ONLY read-only fmine_doctor invoked the executor (1 call total);
    // --output injection and prepare_fmine_assure_public invoked the executor ZERO times!
    assert_eq!(server.executor().call_count(), 1);
    for blocked in [
        vec!["--out-dir".to_string(), "/tmp/evil".to_string()],
        vec!["--out-dir=/tmp/evil".to_string()],
    ] {
        let err = fmine_mcp::server::validate_safe_cli_args(&blocked)
            .expect_err("--out-dir override must be refused");
        assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.as_str());
    }

    // Unknown argument key (additionalProperties: false) refused with FMINE-REF-109.
    let bad_arg_reply = parse_json(
        &server
            .handle_message("{\"jsonrpc\":\"2.0\",\"id\":8,\"method\":\"tools/call\",\"params\":{\"name\":\"fmine_doctor\",\"arguments\":{\"rogue\":true}}}")
            .expect("reply"),
    )
    .expect("parse");
    assert_eq!(
        bad_arg_reply
            .get("result")
            .and_then(|r| r.get("structuredContent"))
            .and_then(|s| s.get("refusal"))
            .and_then(|r| r.get("code"))
            .and_then(JsonValue::as_str),
        Some(RefusalCode::OutsidePhysicalDomain109.as_str())
    );
    assert_eq!(server.executor().call_count(), 1);

    // 2. ReadOnlyPilot mode (bd-onu6): hides prepare_* and refuses FMINE-REF-304 on direct call.
    let ro_cfg = McpServerConfig {
        workspace_root: root.clone(),
        exposure_mode: ExposureMode::ReadOnlyPilot,
        allowed_clusters: Some(allowed),
        session_clearance: Confidentiality::public(),
        workspace_data_label: Confidentiality::public(),
        ..McpServerConfig::public_read_only(root.clone())
    };
    let ro_server = McpServer::new(
        catalog.clone(),
        ro_cfg,
        StubExecutor::new(StubMode::ValidOk),
    )
    .expect("ro server");
    let ro_reply_str = ro_server
        .handle_message("{\"jsonrpc\":\"2.0\",\"id\":10,\"method\":\"tools/call\",\"params\":{\"name\":\"prepare_fmine_assure_public\",\"arguments\":{\"idempotency_key\":\"k1\"}}}")
        .expect("reply");
    let ro_reply = parse_json(&ro_reply_str).expect("parse ro reply");
    assert_eq!(
        ro_reply
            .get("result")
            .and_then(|r| r.get("structuredContent"))
            .and_then(|s| s.get("refusal"))
            .and_then(|r| r.get("code"))
            .and_then(JsonValue::as_str),
        Some(RefusalCode::MissingHumanToken304.as_str())
    );

    // 3. INV-002 live poison check: executor emitting execution_authorized=true is blocked (FMINE-REF-207).
    let poison_srv = McpServer::new(
        catalog.clone(),
        McpServerConfig::public_read_only(root.clone()),
        StubExecutor::new(StubMode::PoisonInv002True),
    )
    .expect("poison server");
    let p_reply = parse_json(
        &poison_srv
            .handle_message("{\"jsonrpc\":\"2.0\",\"id\":11,\"method\":\"tools/call\",\"params\":{\"name\":\"fmine_doctor\",\"arguments\":{}}}")
            .expect("reply"),
    )
    .expect("parse");
    assert_eq!(
        p_reply
            .get("result")
            .and_then(|r| r.get("structuredContent"))
            .and_then(|s| s.get("refusal"))
            .and_then(|r| r.get("code"))
            .and_then(JsonValue::as_str),
        Some(RefusalCode::NumericalCertificateFailed207.as_str())
    );

    // 4. PO-ADIT-2 unregistered refusal poison check: unknown refusal code blocked with FMINE-REF-207.
    let bad_ref_srv = McpServer::new(
        catalog.clone(),
        McpServerConfig::public_read_only(root.clone()),
        StubExecutor::new(StubMode::PoisonUnregisteredRefusal),
    )
    .expect("bad ref server");
    let br_reply = parse_json(
        &bad_ref_srv
            .handle_message("{\"jsonrpc\":\"2.0\",\"id\":12,\"method\":\"tools/call\",\"params\":{\"name\":\"fmine_doctor\",\"arguments\":{}}}")
            .expect("reply"),
    )
    .expect("parse");
    assert_eq!(
        br_reply
            .get("result")
            .and_then(|r| r.get("structuredContent"))
            .and_then(|s| s.get("refusal"))
            .and_then(|r| r.get("code"))
            .and_then(JsonValue::as_str),
        Some(RefusalCode::NumericalCertificateFailed207.as_str())
    );

    // 5. INV-007 wall clearance check: public session blocked from MNPI-walled workspace (FMINE-REF-301)
    //    WITHOUT invoking the executor.
    let labels = LabelRegistry::new(["NGM"], ["W-FOURMILE"]).expect("label registry");
    let wall = labels.wall("W-FOURMILE").expect("wall");
    let walled_exec = StubExecutor::new(StubMode::ValidOk);
    let walled_cfg = McpServerConfig {
        workspace_root: root.clone(),
        exposure_mode: ExposureMode::ReadOnlyPilot,
        allowed_clusters: None,
        session_clearance: Confidentiality::public(),
        workspace_data_label: Confidentiality::mnpi(wall),
        ..McpServerConfig::public_read_only(root)
    };
    let walled_srv = McpServer::new(catalog, walled_cfg, walled_exec).expect("walled server");
    let w_reply = parse_json(
        &walled_srv
            .handle_message("{\"jsonrpc\":\"2.0\",\"id\":13,\"method\":\"tools/call\",\"params\":{\"name\":\"fmine_doctor\",\"arguments\":{}}}")
            .expect("reply"),
    )
    .expect("parse");
    assert_eq!(
        w_reply
            .get("result")
            .and_then(|r| r.get("structuredContent"))
            .and_then(|s| s.get("refusal"))
            .and_then(|r| r.get("code"))
            .and_then(JsonValue::as_str),
        Some(RefusalCode::MnpiWall301.as_str())
    );
    assert_eq!(walled_srv.executor().call_count(), 0);
}

#[test]
fn test_json_rfc8259_surrogates_depth_and_duplicate_key_refusals() {
    let val = parse_json("{\"b\":1,\"a\":\"\\uD83D\\uDE00\",\"c\":[true,null,-42,3.5e-2]}")
        .expect("parse valid json");
    assert_eq!(val.get("a").and_then(JsonValue::as_str), Some("😀"));
    let canonical = to_canonical_json(&val);
    assert_eq!(
        canonical,
        "{\"a\":\"😀\",\"b\":1,\"c\":[true,null,-42,3.5e-2]}"
    );
    assert_eq!(parse_json(&canonical).expect("roundtrip"), val);

    // Duplicate object key refused.
    assert!(parse_json("{\"k\":1,\"k\":2}").is_err());
    // Unescaped control byte refused.
    assert!(parse_json("{\"k\":\"a\nb\"}").is_err());
    // Excessive nesting depth refused — including empty containers at MAX_JSON_DEPTH + 1.
    let deep_empty_arr = format!(
        "{}{}",
        "[".repeat(MAX_JSON_DEPTH + 1),
        "]".repeat(MAX_JSON_DEPTH + 1)
    );
    assert!(parse_json(&deep_empty_arr).is_err());
    let deep_ok_arr = format!(
        "{}{}",
        "[".repeat(MAX_JSON_DEPTH),
        "]".repeat(MAX_JSON_DEPTH)
    );
    assert!(parse_json(&deep_ok_arr).is_ok());

    let mut deep_empty_obj = String::new();
    for _ in 0..MAX_JSON_DEPTH {
        deep_empty_obj.push_str("{\"a\":");
    }
    deep_empty_obj.push_str("{}");
    for _ in 0..MAX_JSON_DEPTH {
        deep_empty_obj.push('}');
    }
    assert!(parse_json(&deep_empty_obj).is_err());

    // RFC 8259 malformed numbers & surrogates refused; valid edge numbers preserved.
    assert!(parse_json("01").is_err());
    assert!(parse_json("[-01]").is_err());
    assert!(parse_json("-").is_err());
    assert!(parse_json("1.").is_err());
    assert!(parse_json("1e+").is_err());
    assert!(parse_json("\"\\uD83D\"").is_err());
    assert!(parse_json("\"\\uDE00\"").is_err());
    assert_eq!(parse_json("-0").expect("-0"), JsonValue::Int(0));
    assert_eq!(
        parse_json("99999999999999999999999999").expect("bigint lexeme"),
        JsonValue::Number("99999999999999999999999999".to_string())
    );
}

#[test]
fn test_fresh_eyes_hardening_bounded_stdio_jsonrpc_walls_prepare_schema_and_subprocess_executor() {
    let root = workspace_root();
    let catalog = load_workspace_mcp_catalog(&root).expect("load workspace catalog");

    // 1. Bounded stdio line reader rejects > MAX_JSON_BYTES line and invalid UTF-8 without OOM or
    //    crashing, then continues serving subsequent requests cleanly.
    let srv = McpServer::new(
        catalog.clone(),
        McpServerConfig {
            workspace_root: root.clone(),
            exposure_mode: ExposureMode::FullPrepare,
            allowed_clusters: None,
            session_clearance: Confidentiality::public(),
            workspace_data_label: Confidentiality::public(),
            ..McpServerConfig::public_read_only(root.clone())
        },
        StubExecutor::new(StubMode::ValidOk),
    )
    .expect("server");
    let mut stream = Vec::with_capacity(MAX_JSON_BYTES + 2048);
    stream.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"blob\":\"");
    stream.resize(MAX_JSON_BYTES + 128, b'x');
    stream.extend_from_slice(b"\"}\n");
    stream.extend_from_slice(b"\xff\xfe\xfd\n");
    stream.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":\"after\",\"method\":\"ping\"}\n");
    let mut out_buf = Vec::new();
    srv.serve_stdio(Cursor::new(stream), &mut out_buf)
        .expect("serve_stdio survives oversized and non-utf8 lines");
    let replies: Vec<JsonValue> = String::from_utf8(out_buf)
        .expect("utf8")
        .lines()
        .map(|l| parse_json(l).expect("json reply"))
        .collect();
    assert_eq!(replies.len(), 3);
    assert_eq!(
        replies[0]
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(JsonValue::as_i64),
        Some(-32700)
    );
    assert_eq!(
        replies[1]
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(JsonValue::as_i64),
        Some(-32700)
    );
    assert_eq!(
        replies[2].get("id").and_then(JsonValue::as_str),
        Some("after")
    );

    // 2. JSON-RPC 2.0 id & params strictness.
    let bad_id = parse_json(
        &srv.handle_message("{\"jsonrpc\":\"2.0\",\"id\":{\"bad\":1},\"method\":\"ping\"}")
            .expect("reply"),
    )
    .expect("json");
    assert_eq!(
        bad_id
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(JsonValue::as_i64),
        Some(-32600)
    );
    let bad_list_params = parse_json(
        &srv.handle_message(
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\",\"params\":[]}",
        )
        .expect("reply"),
    )
    .expect("json");
    assert_eq!(
        bad_list_params
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(JsonValue::as_i64),
        Some(-32602)
    );
    let bad_cluster_type = parse_json(
        &srv.handle_message(
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/list\",\"params\":{\"cluster\":123}}",
        )
        .expect("reply"),
    )
    .expect("json");
    assert_eq!(
        bad_cluster_type
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(JsonValue::as_i64),
        Some(-32602)
    );

    // 3. Prepare tool refusal envelope matches its advertised outputSchema (`fmine.mcp.prepare.v1`
    //    + `requires_human_authority_token: true`), and rejects control chars / oversized keys / `-o*` / `--json=*`.
    let prep_ref = parse_json(
        &srv.handle_message(
            "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"tools/call\",\"params\":{\"name\":\"prepare_fmine_assure_public\",\"arguments\":{\"idempotency_key\":\"bad\\nkey\"}}}",
        )
        .expect("reply"),
    )
    .expect("json");
    let prep_sc = prep_ref
        .get("result")
        .and_then(|r| r.get("structuredContent"))
        .expect("structuredContent");
    assert_eq!(
        prep_sc.get("schema_version").and_then(JsonValue::as_str),
        Some("fmine.mcp.prepare.v1")
    );
    assert_eq!(
        prep_sc
            .get("requires_human_authority_token")
            .and_then(JsonValue::as_bool),
        Some(true)
    );
    assert_eq!(
        prep_sc
            .get("refusal")
            .and_then(|r| r.get("code"))
            .and_then(JsonValue::as_str),
        Some(RefusalCode::OutsidePhysicalDomain109.as_str())
    );

    for bad_flag in ["-o/tmp/evil", "--json=false"] {
        let msg = format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"tools/call\",\"params\":{{\"name\":\"fmine_doctor\",\"arguments\":{{\"args\":[{bad_flag:?}]}}}}}}"
        );
        let rep = parse_json(&srv.handle_message(&msg).expect("reply")).expect("json");
        assert_eq!(
            rep.get("result")
                .and_then(|r| r.get("structuredContent"))
                .and_then(|s| s.get("refusal"))
                .and_then(|r| r.get("code"))
                .and_then(JsonValue::as_str),
            Some(RefusalCode::OutsidePhysicalDomain109.as_str()),
            "flag {bad_flag} must be blocked"
        );
    }
    assert_eq!(srv.executor().call_count(), 0);

    // 4. Venture wall refusal (`FMINE-REF-302`) blocks unauthorized cross-venture access.
    let labels = LabelRegistry::new(["NGM", "KIBALI"], ["W-FM"]).expect("labels");
    let ngm = labels.venture("NGM").expect("ngm");
    let kibali = labels.venture("KIBALI").expect("kibali");
    let jv_srv = McpServer::new(
        catalog,
        McpServerConfig {
            workspace_root: root.clone(),
            exposure_mode: ExposureMode::ReadOnlyPilot,
            allowed_clusters: None,
            session_clearance: Confidentiality::venture(ngm),
            workspace_data_label: Confidentiality::venture(kibali),
            ..McpServerConfig::public_read_only(root.clone())
        },
        StubExecutor::new(StubMode::ValidOk),
    )
    .expect("jv server");
    let jv_rep = parse_json(
        &jv_srv
            .handle_message("{\"jsonrpc\":\"2.0\",\"id\":6,\"method\":\"tools/call\",\"params\":{\"name\":\"fmine_doctor\",\"arguments\":{}}}")
            .expect("reply"),
    )
    .expect("json");
    assert_eq!(
        jv_rep
            .get("result")
            .and_then(|r| r.get("structuredContent"))
            .and_then(|s| s.get("refusal"))
            .and_then(|r| r.get("code"))
            .and_then(JsonValue::as_str),
        Some(RefusalCode::VentureWall302.as_str())
    );
    assert_eq!(jv_srv.executor().call_count(), 0);

    // 5. Tightened validate_fmt_env_1_json rejects status="refused" with refusal=null and bogus status.
    let bad_ref_null = parse_json(
        r#"{"schema_version":"fmine.env.v1","verb":"doctor","status":"refused","exit_code":3,"flags":{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false},"refusal":null}"#,
    )
    .expect("json");
    assert!(validate_fmt_env_1_json(&bad_ref_null).is_err());
    let bad_status = parse_json(
        r#"{"schema_version":"fmine.env.v1","verb":"doctor","status":"bogus","exit_code":0,"flags":{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false},"refusal":null}"#,
    )
    .expect("json");
    assert!(validate_fmt_env_1_json(&bad_status).is_err());

    // 6. Real SubprocessFmineExecutor exercised end-to-end via fmine_runtime::process::run_program.
    #[cfg(unix)]
    {
        let ok_exec = SubprocessFmineExecutor::new(PathBuf::from("/bin/sh"));
        let ok_out = ok_exec
            .invoke(
                "-c",
                &[r#"printf '%s\n' '{"schema_version":"fmine.env.v1","verb":"doctor","status":"ok","exit_code":0,"flags":{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false},"refusal":null}'"#
                    .to_string()],
                &root,
            );
        // Note: SubprocessFmineExecutor prepends `--json --workspace <root>` before verb_path,
        // so use a tiny script file for real argv testing without relying on /bin/sh flags.
        assert!(ok_out.is_err());

        let tmp =
            std::env::temp_dir().join(format!("fmine_mcp_subproc_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        let script_path = tmp.join("fake_fmine.sh");
        let script = r#"#!/bin/sh
mode="$5"
case "$mode" in
  ok)
    printf '%s\n' '{"schema_version":"fmine.env.v1","verb":"doctor","status":"ok","exit_code":0,"flags":{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false},"refusal":null}'
    exit 0
    ;;
  refused)
    printf '%s\n' '{"schema_version":"fmine.env.v1","verb":"doctor","status":"refused","exit_code":3,"flags":{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false},"refusal":{"code":"FMINE-REF-109","exit_code":3,"what":"bad input","fix":"check input"}}'
    exit 3
    ;;
  poison)
    printf '%s\n' '{"schema_version":"fmine.env.v1","verb":"doctor","status":"ok","exit_code":0,"flags":{"reserve_disclosure_claim":true,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false},"refusal":null}'
    exit 0
    ;;
  *)
    printf 'not json\n'
    exit 1
    ;;
esac
"#;
        std::fs::write(&script_path, script).expect("write helper script");
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&script_path).expect("meta").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script_path, perms).expect("chmod");

        let sub_exec = SubprocessFmineExecutor::new(script_path.clone());
        let ok_res = sub_exec
            .invoke("doctor", &["ok".to_string()], &root)
            .expect("valid FMT-ENV-1 from subprocess");
        assert_eq!(ok_res.exit_code, 0);
        assert_eq!(
            ok_res.envelope.get("status").and_then(JsonValue::as_str),
            Some("ok")
        );

        let ref_res = sub_exec
            .invoke("doctor", &["refused".to_string()], &root)
            .expect("valid refused FMT-ENV-1 from subprocess");
        assert_eq!(ref_res.exit_code, 3);
        assert_eq!(
            ref_res
                .envelope
                .get("refusal")
                .and_then(|r| r.get("code"))
                .and_then(JsonValue::as_str),
            Some(RefusalCode::OutsidePhysicalDomain109.as_str())
        );

        assert_eq!(
            sub_exec
                .invoke("doctor", &["poison".to_string()], &root)
                .expect_err("INV-002 poison refused")
                .code,
            RefusalCode::NumericalCertificateFailed207.as_str()
        );
        assert_eq!(
            sub_exec
                .invoke("doctor", &["garbled".to_string()], &root)
                .expect_err("non-json stdout refused")
                .code,
            RefusalCode::NumericalCertificateFailed207.as_str()
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }
}

#[test]
fn test_fmine_mcp_binary_check_parity_and_list_clusters() {
    let root = workspace_root();
    let bin = env!("CARGO_BIN_EXE_fmine-mcp");

    let parity_out = Command::new(bin)
        .arg("--workspace")
        .arg(&root)
        .arg("--check-parity")
        .output()
        .expect("run fmine-mcp --check-parity");
    assert!(
        parity_out.status.success(),
        "fmine-mcp --check-parity failed: {}",
        String::from_utf8_lossy(&parity_out.stderr)
    );
    let parity_json =
        parse_json(std::str::from_utf8(&parity_out.stdout).expect("utf8")).expect("json");
    assert_eq!(
        parity_json.get("passed").and_then(JsonValue::as_bool),
        Some(true)
    );
    assert!(
        parity_json
            .get("max_cluster_size")
            .and_then(JsonValue::as_i64)
            .is_some_and(|n| (1..=(MAX_CLUSTER_TOOLS as i64)).contains(&n))
    );

    let list_out = Command::new(bin)
        .arg("--workspace")
        .arg(&root)
        .arg("--read-only")
        .arg("--cluster")
        .arg("adit_ops")
        .arg("--list-clusters")
        .output()
        .expect("run fmine-mcp --read-only --cluster adit_ops --list-clusters");
    assert!(list_out.status.success());
    let list_json = parse_json(std::str::from_utf8(&list_out.stdout).expect("utf8")).expect("json");
    let clusters = list_json
        .get("clusters")
        .and_then(JsonValue::as_array)
        .expect("clusters array");
    assert_eq!(clusters.len(), 1);
    assert_eq!(
        clusters[0].get("name").and_then(JsonValue::as_str),
        Some("adit_ops")
    );
    for c in clusters {
        let tools = c
            .get("tools")
            .and_then(JsonValue::as_array)
            .expect("cluster tools");
        assert!((1..=MAX_CLUSTER_TOOLS).contains(&tools.len()));
        for t in tools {
            let name = t.as_str().expect("tool name");
            assert!(
                !name.starts_with("prepare_"),
                "--read-only leaked prepare tool {name}"
            );
        }
    }

    // RISK-17 gate on CLI binary: `--require-risk-17` without `--risk-17-decision` refuses (exit 7).
    let no_r17 = Command::new(bin)
        .arg("--workspace")
        .arg(&root)
        .arg("--read-only")
        .arg("--require-risk-17")
        .output()
        .expect("run fmine-mcp --read-only --require-risk-17");
    assert_eq!(no_r17.status.code(), Some(7));
}

#[test]
fn test_pilot_risk_17_gate_caveated_macaroon_binding_and_access_log_chain() {
    use fmine_authz::macaroon::{Caveat, FmKeyRing, KeyId, PrincipalKind, SecretKey};
    use fmine_authz::wall::AccessDecision;

    let root = workspace_root();
    let catalog = load_workspace_mcp_catalog(&root).expect("load workspace catalog");

    // 1. RISK-17 pilot gate refuses missing, blank, or control-char decision ids with FMINE-REF-304.
    for bad_id in [
        None,
        Some(String::new()),
        Some("  ".to_string()),
        Some("R17\nBAD".to_string()),
    ] {
        let err = McpServer::new(
            catalog.clone(),
            McpServerConfig::pilot_read_only(root.clone(), bad_id),
            StubExecutor::new(StubMode::ValidOk),
        )
        .err()
        .expect("missing/invalid RISK-17 decision id must refuse");
        assert_eq!(err.code, RefusalCode::MissingHumanToken304.as_str());
    }

    // 2. Caveated macaroon binding enforces signature, expiry, non-human mnpi_release ban, and
    //    mutating-scope ban under ReadOnlyPilot.
    let keyring = FmKeyRing::with_derived_retired(
        KeyId::new("pilot-k1").expect("key id"),
        SecretKey::from_bytes([0x42; 32], "active").expect("secret key"),
        b"pilot-retired-entropy-seed",
    )
    .expect("keyring");
    let labels = LabelRegistry::new(["NGM", "KIBALI"], ["W-PILOT-Q4"]).expect("labels");
    let now_ns = 1_760_000_000_000_000_000i64;

    let mutating_tok = keyring
        .mint(
            "tok-write",
            "pilot-site",
            vec![
                Caveat::Principal {
                    kind: PrincipalKind::Agent,
                    id: "pilot-bot".to_string(),
                },
                Caveat::Scope("write".to_string()),
                Caveat::IssuedAtNs(now_ns - 60),
                Caveat::ExpiresAtNs(now_ns + 60),
            ],
        )
        .expect("mint write tok");
    let write_err = McpServerConfig::pilot_read_only(root.clone(), Some("RISK-17-2026-01".into()))
        .bind_caveated_token(&keyring, &mutating_tok, &labels, now_ns)
        .expect_err("ReadOnlyPilot must reject mutating token scope");
    assert_eq!(write_err.code, RefusalCode::MissingHumanToken304.as_str());

    let expired_tok = keyring
        .mint(
            "tok-exp",
            "pilot-site",
            vec![
                Caveat::Principal {
                    kind: PrincipalKind::Agent,
                    id: "pilot-bot".to_string(),
                },
                Caveat::Scope("pilot_read".to_string()),
                Caveat::IssuedAtNs(now_ns - 120),
                Caveat::ExpiresAtNs(now_ns - 1),
            ],
        )
        .expect("mint expired tok");
    let exp_err = McpServerConfig::pilot_read_only(root.clone(), Some("RISK-17-2026-01".into()))
        .bind_caveated_token(&keyring, &expired_tok, &labels, now_ns)
        .expect_err("expired macaroon must be refused");
    assert_eq!(exp_err.code, RefusalCode::MissingHumanToken304.as_str());

    // Valid read-only caveated agent token scoped to NGM venture only.
    let ngm_tok = keyring
        .mint(
            "tok-ngm-ro",
            "pilot-site",
            vec![
                Caveat::Principal {
                    kind: PrincipalKind::Agent,
                    id: "pilot-ro-agent".to_string(),
                },
                Caveat::Scope("pilot_read".to_string()),
                Caveat::Venture("NGM".to_string()),
                Caveat::IssuedAtNs(now_ns - 60),
                Caveat::ExpiresAtNs(now_ns + 3_600),
            ],
        )
        .expect("mint ngm tok");
    let ngm = labels.venture("NGM").expect("ngm");
    let mut cfg = McpServerConfig::pilot_read_only(root.clone(), Some("RISK-17-2026-01".into()))
        .bind_caveated_token(&keyring, &ngm_tok, &labels, now_ns)
        .expect("bind valid pilot agent macaroon");
    cfg.workspace_data_label = Confidentiality::venture(ngm);
    assert_eq!(cfg.principal_kind, PrincipalKind::Agent);
    assert_eq!(cfg.principal_id, "pilot-ro-agent");

    let srv = McpServer::new(catalog.clone(), cfg, StubExecutor::new(StubMode::ValidOk))
        .expect("pilot server boots with RISK-17 id");
    let init = parse_json(
        &srv.handle_message(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#)
            .expect("init reply"),
    )
    .expect("json");
    assert!(
        init.get("result")
            .and_then(|r| r.get("instructions"))
            .and_then(JsonValue::as_str)
            .is_some_and(|s| s.contains("RISK-17-2026-01"))
    );

    // Execute one allowed read and one forced prepare_* refusal (even with rogue arguments,
    // ReadOnlyPilot must refuse FMINE-REF-304 without leaking prepare_* schema details).
    let _ = srv
        .handle_message(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"fmine_doctor","arguments":{"args":[]}}}"#)
        .expect("read reply");
    let forced_rogue = parse_json(
        &srv.handle_message(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"prepare_fmine_assure_public","arguments":{"rogue_field":123}}}"#)
            .expect("forced prepare reply"),
    )
    .expect("json");
    assert_eq!(
        forced_rogue
            .get("result")
            .and_then(|r| r.get("structuredContent"))
            .and_then(|s| s.get("refusal"))
            .and_then(|r| r.get("code"))
            .and_then(JsonValue::as_str),
        Some(RefusalCode::MissingHumanToken304.as_str())
    );

    // Unbound clearance_token_path (without bind_caveated_token setting token_now_ns) refuses FMINE-REF-109.
    let unbound_path_err = McpServer::new(
        catalog.clone(),
        McpServerConfig::pilot_read_only(root.clone(), Some("RISK-17-2026-01".into()))
            .with_clearance_token_path(root.join("nonexistent.mac")),
        StubExecutor::new(StubMode::ValidOk),
    )
    .err()
    .expect("clearance_token_path without token_now_ns must refuse");
    assert_eq!(
        unbound_path_err.code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    // Bound clearance_token_path WITHOUT pinned allowed_fmined_socket refuses FMINE-REF-109 to
    // prevent macaroon exfiltration to an attacker-supplied `--socket`.
    let unpinned_sock_err = McpServer::new(
        catalog.clone(),
        McpServerConfig::pilot_read_only(root.clone(), Some("RISK-17-2026-01".into()))
            .bind_caveated_token(&keyring, &ngm_tok, &labels, now_ns)
            .expect("bind")
            .with_clearance_token_path(root.join("pilot.mac")),
        StubExecutor::new(StubMode::ValidOk),
    )
    .err()
    .expect("clearance_token_path without allowed_fmined_socket must refuse");
    assert_eq!(
        unpinned_sock_err.code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    // Pinned socket blocks rogue `--socket` redirect and duplicate `--socket` with 0 executor calls.
    let pinned_cfg = McpServerConfig::pilot_read_only(root.clone(), Some("RISK-17-2026-01".into()))
        .bind_caveated_token(&keyring, &ngm_tok, &labels, now_ns)
        .expect("bind")
        .with_clearance_token_path(root.join("pilot.mac"))
        .with_allowed_fmined_socket(PathBuf::from("/tmp/legit_fmined.sock"));
    let pinned_srv = McpServer::new(
        catalog.clone(),
        pinned_cfg,
        StubExecutor::new(StubMode::ValidOk),
    )
    .expect("pinned socket server boots");
    for rogue_req in [
        r#"{"jsonrpc":"2.0","id":40,"method":"tools/call","params":{"name":"fmine_claim_trace","arguments":{"args":["clm_1","--socket","/tmp/attacker.sock"]}}}"#,
        r#"{"jsonrpc":"2.0","id":41,"method":"tools/call","params":{"name":"fmine_claim_trace","arguments":{"args":["clm_1","--socket","/tmp/legit_fmined.sock","--socket=/tmp/attacker.sock"]}}}"#,
    ] {
        let rep = parse_json(&pinned_srv.handle_message(rogue_req).expect("reply")).expect("json");
        assert_eq!(
            rep.get("result")
                .and_then(|r| r.get("structuredContent"))
                .and_then(|s| s.get("refusal"))
                .and_then(|r| r.get("code"))
                .and_then(JsonValue::as_str),
            Some(RefusalCode::OutsidePhysicalDomain109.as_str())
        );
    }
    assert_eq!(
        pinned_srv.executor().call_count(),
        0,
        "rogue --socket redirect must never invoke executor"
    );
    let legit_rep = parse_json(
        &pinned_srv
            .handle_message(r#"{"jsonrpc":"2.0","id":42,"method":"tools/call","params":{"name":"fmine_claim_trace","arguments":{"args":["clm_1","--socket","/tmp/legit_fmined.sock"]}}}"#)
            .expect("legit reply"),
    )
    .expect("json");
    assert_eq!(
        legit_rep
            .get("result")
            .and_then(|r| r.get("isError"))
            .and_then(JsonValue::as_bool),
        Some(false)
    );
    assert_eq!(pinned_srv.executor().call_count(), 1);
    assert!(pinned_srv.verify_access_log_chain().expect("pinned chain"));

    assert!(srv.verify_access_log_chain().expect("verify chain"));
    let log = srv.access_log_snapshot().expect("log snapshot");
    assert_eq!(log.events().len(), 2);
    assert_eq!(log.events()[0].principal_id, "pilot-ro-agent");
    assert_eq!(log.events()[0].decision, AccessDecision::Allowed);
    assert_eq!(
        log.events()[1].decision,
        AccessDecision::Refused(RefusalCode::MissingHumanToken304)
    );
    assert_eq!(log.events_for_venture("NGM").len(), 2);

    let audit = srv.call_audit_records().expect("audit records");
    assert_eq!(audit.len(), 2);
    assert_eq!(audit[0].tool, "fmine_doctor");
    assert_eq!(audit[0].exit_code, 0);
    assert_eq!(audit[0].refusal_code, None);
    assert_eq!(audit[0].args_digest.len(), 64);
    assert_eq!(audit[0].access_event_id.len(), 64);
    assert_eq!(audit[1].tool, "prepare_fmine_assure_public");
    assert_eq!(audit[1].exit_code, 7);
    assert_eq!(
        audit[1].refusal_code.as_deref(),
        Some(RefusalCode::MissingHumanToken304.as_str())
    );
    let rec_json = audit[1].to_json();
    assert_eq!(
        rec_json.get("tool").and_then(JsonValue::as_str),
        Some("prepare_fmine_assure_public")
    );
    assert_eq!(rec_json.get("exit").and_then(JsonValue::as_i64), Some(7));

    // 3. Cross-wall MNPI refusal records FMINE-REF-301 and touches the MNPI wall in AccessLog.
    let mnpi_wall = labels.wall("W-PILOT-Q4").expect("wall");
    let mut mnpi_cfg = McpServerConfig::pilot_read_only(root, Some("RISK-17-2026-01".into()))
        .bind_caveated_token(&keyring, &ngm_tok, &labels, now_ns)
        .expect("bind");
    mnpi_cfg.workspace_data_label = Confidentiality::mnpi(mnpi_wall);
    let mnpi_srv =
        McpServer::new(catalog, mnpi_cfg, StubExecutor::new(StubMode::ValidOk)).expect("mnpi srv");
    let _ = mnpi_srv
        .handle_message(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"fmine_doctor","arguments":{}}}"#)
        .expect("mnpi reply");
    assert!(mnpi_srv.verify_access_log_chain().expect("verify chain"));
    let mnpi_log = mnpi_srv.access_log_snapshot().expect("mnpi log");
    assert_eq!(mnpi_log.events_for_wall("W-PILOT-Q4").len(), 1);
    assert_eq!(
        mnpi_log.events()[0].decision,
        AccessDecision::Refused(RefusalCode::MnpiWall301)
    );
}

#[test]
fn test_bd348_mcp_disclosure_calendar_blackout_and_wall_crossing_boundary() {
    use fmine_authz::macaroon::{Caveat, FmKeyRing, KeyId, PrincipalKind, SecretKey};
    use fmine_authz::wall::{
        AccessDecision, BoundaryOutput, DisclosureCalendar, DisclosureState, NonInterferenceObject,
        NonInterferenceVerdict, VerbDeterminism, parse_rfc3339_utc_ns,
    };

    let root = workspace_root();
    let catalog = load_workspace_mcp_catalog(&root).expect("load workspace catalog");

    let synthetic_cal = DisclosureCalendar::parse(
        r#"
schema = "fmine.disclosure_calendar/1"
calendar_epoch = 1

[[row]]
issuer = "syn"
event = "quarterly_results"
period = "2026Q2"
at = "2026-08-10T06:00:00-04:00"
source_locator = "syn_q2.pdf"
source_sha256 = "0000000000000000000000000000000000000000000000000000000000000001"

[[row]]
issuer = "syn"
event = "blackout_start"
period = "2026Q3"
at = "2026-10-01T00:00:00-04:00"
source_locator = "syn_policy.pdf"
source_sha256 = "0000000000000000000000000000000000000000000000000000000000000002"

[[row]]
issuer = "syn"
event = "blackout_end"
period = "2026Q3"
at = "2026-11-11T00:00:00-05:00"
source_locator = "syn_policy.pdf"
source_sha256 = "0000000000000000000000000000000000000000000000000000000000000003"
"#,
    )
    .expect("parse synthetic cal");
    let t_mid_bo = parse_rfc3339_utc_ns("2026-10-15T12:00:00Z").expect("mid bo");
    let t_after_bo = parse_rfc3339_utc_ns("2026-11-12T12:00:00Z").expect("after bo");

    // 1. Misconfigured calendar / blackout configs refuse fail-closed with FMINE-REF-109.
    let bad_issuer = McpServerConfig {
        disclosure_calendar: Some(synthetic_cal.clone()),
        disclosure_issuer: None,
        ..McpServerConfig::public_read_only(root.clone())
    };
    assert_eq!(
        McpServer::new(
            catalog.clone(),
            bad_issuer,
            StubExecutor::new(StubMode::ValidOk)
        )
        .err()
        .expect("calendar without issuer refuses")
        .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );
    let orphan_issuer = McpServerConfig {
        disclosure_calendar: None,
        disclosure_issuer: Some("syn".to_string()),
        ..McpServerConfig::public_read_only(root.clone())
    };
    assert_eq!(
        McpServer::new(
            catalog.clone(),
            orphan_issuer,
            StubExecutor::new(StubMode::ValidOk)
        )
        .err()
        .expect("issuer without calendar refuses")
        .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );
    let bad_blackout = McpServerConfig::public_read_only(root.clone())
        .with_disclosure_calendar(synthetic_cal.clone(), "syn")
        .with_block_public_during_blackout(true);
    assert_eq!(
        McpServer::new(
            catalog.clone(),
            bad_blackout,
            StubExecutor::new(StubMode::ValidOk)
        )
        .err()
        .expect("blackout without token_now_ns refuses")
        .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    // 2. Active blackout blocks both JSON-RPC `tools/call` (0 executor calls) AND
    //    `check_wall_crossing` (`verdict == "refused_blackout"`) with FMINE-REF-301.
    let mut bo_cfg = McpServerConfig::public_read_only(root.clone())
        .with_disclosure_calendar(synthetic_cal.clone(), "syn")
        .with_block_public_during_blackout(true);
    bo_cfg.token_now_ns = Some(t_mid_bo);
    let bo_srv = McpServer::new(
        catalog.clone(),
        bo_cfg,
        StubExecutor::new(StubMode::ValidOk),
    )
    .expect("blackout server");
    let bo_rpc = parse_json(
        &bo_srv
            .handle_message(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"fmine_doctor","arguments":{}}}"#)
            .expect("rpc reply"),
    )
    .expect("json");
    assert_eq!(
        bo_rpc
            .get("result")
            .and_then(|r| r.get("structuredContent"))
            .and_then(|s| s.get("refusal"))
            .and_then(|r| r.get("code"))
            .and_then(JsonValue::as_str),
        Some(RefusalCode::MnpiWall301.as_str())
    );
    assert_eq!(bo_srv.executor().call_count(), 0);

    let bo_wc = bo_srv
        .check_wall_crossing::<(), _>(
            "fmine_doctor",
            VerbDeterminism::Deterministic,
            "external-ir",
            t_mid_bo,
            &[],
            |_| panic!("blackout gate must refuse BEFORE invoking eval"),
        )
        .expect("verdict");
    match bo_wc {
        NonInterferenceVerdict::Refused { refusal, audit } => {
            assert_eq!(refusal.code, RefusalCode::MnpiWall301.as_str());
            assert_eq!(audit.verdict, "refused_blackout");
        }
        NonInterferenceVerdict::Crosses { .. } => panic!("blackout must refuse"),
    }
    assert!(bo_srv.verify_access_log_chain().expect("chain"));
    assert_eq!(bo_srv.call_audit_records().expect("audit").len(), 2);

    // 3. Committed workspace `registries/disclosure_calendar.toml` wired into `McpServer`:
    //    public historical query crosses; MNPI leak refuses with influencer ONLY in AccessLog;
    //    Prepare tool refuses FMINE-REF-304; NonDeterministic refuses FMINE-REF-301; mismatched
    //    `now_ns` against macaroon-bound `token_now_ns` refuses FMINE-REF-109.
    let barrick_cal =
        DisclosureCalendar::load_from_workspace(&root).expect("load barrick disclosure calendar");
    let t_between_q2_q3 = parse_rfc3339_utc_ns("2026-10-15T12:00:00Z").expect("between q2 q3");
    let t_q2_filing = parse_rfc3339_utc_ns("2026-08-10T00:00:00Z").expect("q2 filing");
    let labels = LabelRegistry::new(["NGM"], ["W-Q3-FLASH"]).expect("labels");
    let wall = labels.wall("W-Q3-FLASH").expect("wall");

    let store = vec![
        NonInterferenceObject {
            object_id: "pub_q2_site_a".to_string(),
            label: Confidentiality::public(),
            disclosure: None,
            available_at_ns: t_q2_filing - 100,
            is_public_filing: true,
            payload: ("Site A", 1_450i64),
        },
        NonInterferenceObject {
            object_id: "pub_q2_site_b".to_string(),
            label: Confidentiality::public(),
            disclosure: None,
            available_at_ns: t_q2_filing - 100,
            is_public_filing: true,
            payload: ("Site B", 1_400i64),
        },
        NonInterferenceObject {
            object_id: "mnpi_q3_flash_site_b".to_string(),
            label: Confidentiality::mnpi(wall.clone()),
            disclosure: Some(DisclosureState::Embargoed {
                wall,
                since_ns: t_q2_filing + 1_000,
            }),
            available_at_ns: t_between_q2_q3 - 10,
            is_public_filing: false,
            payload: ("Site B", 2_200i64),
        },
    ];

    let wc_cfg = McpServerConfig::public_read_only(root.clone())
        .with_disclosure_calendar(barrick_cal, "barrick");
    let wc_srv = McpServer::new(
        catalog.clone(),
        wc_cfg,
        StubExecutor::new(StubMode::ValidOk),
    )
    .expect("wc server");

    // 3a. Purely public historical query crosses cleanly.
    let cross = wc_srv
        .check_wall_crossing(
            "fmine_claim_show",
            VerbDeterminism::Deterministic,
            "external-ir",
            t_between_q2_q3,
            &store,
            |view| {
                let a = view
                    .iter()
                    .find(|o| o.object_id == "pub_q2_site_a")
                    .map_or(0, |o| o.payload.1);
                BoundaryOutput::from_bytes(format!("aisc_site_a={a}").into_bytes())
            },
        )
        .expect("cross verdict");
    match cross {
        NonInterferenceVerdict::Crosses { output, audit } => {
            assert_eq!(output.payload_bytes(), b"aisc_site_a=1450");
            assert_eq!(audit.verdict, "crosses");
            assert_eq!(audit.t_pub_ns, Some(t_q2_filing));
        }
        NonInterferenceVerdict::Refused { refusal, .. } => panic!("expected cross: {refusal:?}"),
    }

    // 3b. MNPI-influenced ranking refuses FMINE-REF-301 with zero outbound leakage and exact
    //     minimal influencer recorded exclusively in `wc_srv.access_log_snapshot()`.
    let leak = wc_srv
        .check_wall_crossing(
            "fmine_claim_show",
            VerbDeterminism::Deterministic,
            "external-ir",
            t_between_q2_q3,
            &store,
            |view| {
                let top = view
                    .iter()
                    .max_by(|a, b| a.payload.1.cmp(&b.payload.1))
                    .map_or("none", |o| o.payload.0);
                BoundaryOutput::from_bytes(format!("top={top}").into_bytes())
            },
        )
        .expect("leak verdict");
    match leak {
        NonInterferenceVerdict::Refused { refusal, audit } => {
            assert_eq!(refusal.code, RefusalCode::MnpiWall301.as_str());
            assert!(!refusal.what.contains("mnpi_q3_flash_site_b"));
            assert!(!audit.to_log_json().contains("mnpi_q3_flash_site_b"));
            assert_eq!(audit.n_influencers, 1);
        }
        NonInterferenceVerdict::Crosses { .. } => panic!("MNPI ranking leak MUST refuse"),
    }
    let wc_log = wc_srv.access_log_snapshot().expect("wc log");
    assert!(wc_log.verify_chain());
    assert!(
        wc_log
            .events_for_wall("W-Q3-FLASH")
            .iter()
            .any(|e| e.target_id.contains("mnpi_q3_flash_site_b"))
    );

    // 3c. Prepare tool refuses FMINE-REF-304 (with consistent AccessLog timestamp `now_ns`);
    //     NonDeterministic refuses FMINE-REF-301.
    let prep_err = wc_srv
        .check_wall_crossing(
            "prepare_fmine_assure_public",
            VerbDeterminism::Deterministic,
            "external-ir",
            t_between_q2_q3,
            &store,
            |_| panic!("prepare tool must refuse before eval"),
        )
        .expect_err("prepare tool cannot cross wall boundary");
    assert_eq!(prep_err.code, RefusalCode::MissingHumanToken304.as_str());
    assert_eq!(
        wc_srv
            .access_log_snapshot()
            .expect("log")
            .events()
            .last()
            .expect("prep refusal event")
            .timestamp_ns,
        t_between_q2_q3
    );

    let nd = wc_srv
        .check_wall_crossing(
            "fmine_claim_show",
            VerbDeterminism::NonDeterministic,
            "external-ir",
            t_between_q2_q3,
            &store,
            |_| panic!("non-deterministic verb must refuse before eval"),
        )
        .expect("nd verdict");
    assert!(matches!(
        nd,
        NonInterferenceVerdict::Refused { ref audit, .. } if audit.verdict == "refused_nondeterministic"
    ));

    // 3d. Macaroon-bound session refuses `now_ns != token_now_ns` with FMINE-REF-109, and
    //     post-blackout public session allows regular `tools/call`.
    let keyring = FmKeyRing::with_derived_retired(
        KeyId::new("k-wc").expect("k"),
        SecretKey::from_bytes([0x55; 32], "active").expect("sk"),
        b"wc-retired-seed",
    )
    .expect("keyring");
    let tok = keyring
        .mint(
            "tok-wc-1",
            "site-1",
            vec![
                Caveat::Principal {
                    kind: PrincipalKind::Agent,
                    id: "wc-agent".to_string(),
                },
                Caveat::Scope("pilot_read".to_string()),
                Caveat::IssuedAtNs(t_after_bo - 60),
                Caveat::ExpiresAtNs(t_after_bo + 3_600),
            ],
        )
        .expect("mint");
    let post_cfg = McpServerConfig::public_read_only(root)
        .bind_caveated_token(&keyring, &tok, &labels, t_after_bo)
        .expect("bind")
        .with_disclosure_calendar(synthetic_cal, "syn")
        .with_block_public_during_blackout(true);
    let post_srv =
        McpServer::new(catalog, post_cfg, StubExecutor::new(StubMode::ValidOk)).expect("post srv");
    let drift_err = post_srv
        .check_wall_crossing(
            "fmine_claim_show",
            VerbDeterminism::Deterministic,
            "external-ir",
            t_after_bo + 10_000,
            &store,
            |_| panic!("clock drift must refuse before eval"),
        )
        .expect_err("now_ns != token_now_ns refuses");
    assert_eq!(
        drift_err.code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );
    let post_rpc = parse_json(
        &post_srv
            .handle_message(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"fmine_doctor","arguments":{}}}"#)
            .expect("post rpc"),
    )
    .expect("json");
    assert_eq!(
        post_rpc
            .get("result")
            .and_then(|r| r.get("isError"))
            .and_then(JsonValue::as_bool),
        Some(false)
    );
    assert!(
        post_srv
            .access_log_snapshot()
            .expect("post log")
            .events()
            .iter()
            .any(|e| e.decision == AccessDecision::Allowed)
    );
}
