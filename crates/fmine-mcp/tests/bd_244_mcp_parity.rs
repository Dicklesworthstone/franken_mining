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
    ExposureMode, JsonValue, MAX_CLUSTER_TOOLS, MAX_JSON_DEPTH, McpServer, McpServerConfig,
    ToolExecutor, ToolInvocationOutput, ToolKind, load_workspace_mcp_catalog, parse_json,
    parse_verbs_registry, project_mcp_catalog, to_canonical_json, verify_mcp_parity,
    verify_workspace_mcp_parity,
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

    // 1. Standard FullPrepare session scoped to 2 clusters (adit_ops + bullion_assurance).
    let mut allowed = BTreeSet::new();
    allowed.insert("adit_ops".to_string());
    allowed.insert("bullion_assurance".to_string());
    let cfg = McpServerConfig {
        workspace_root: root.clone(),
        exposure_mode: ExposureMode::FullPrepare,
        allowed_clusters: Some(allowed.clone()),
        session_clearance: Confidentiality::public(),
        workspace_data_label: Confidentiality::public(),
    };
    let exec = StubExecutor::new(StubMode::ValidOk);
    let server = McpServer::new(catalog.clone(), cfg, exec).expect("server");

    let script = concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/list\",\"params\":{\"cluster\":\"adit_ops\"}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"tools/call\",\"params\":{\"name\":\"fmine_doctor\",\"arguments\":{\"args\":[]}}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"tools/call\",\"params\":{\"name\":\"fmine_doctor\",\"arguments\":{\"args\":[\"--output\",\"/tmp/evil\"]}}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":6,\"method\":\"tools/call\",\"params\":{\"name\":\"prepare_fmine_assure_public\",\"arguments\":{\"args\":[\"--issuer\",\"barrick\"]}}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"tools/call\",\"params\":{\"name\":\"prepare_fmine_assure_public\",\"arguments\":{\"idempotency_key\":\"idem-001\",\"rationale\":\"M0 review\",\"args\":[\"--issuer\",\"barrick\"]}}}\n",
    );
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
    // id 3: tools/list for adit_ops has <= 7 tools
    let adit_tools = replies[2]
        .get("result")
        .and_then(|r| r.get("tools"))
        .and_then(JsonValue::as_array)
        .expect("tools array");
    assert!((1..=MAX_CLUSTER_TOOLS).contains(&adit_tools.len()));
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
        workspace_root: root,
        exposure_mode: ExposureMode::ReadOnlyPilot,
        allowed_clusters: None,
        session_clearance: Confidentiality::public(),
        workspace_data_label: Confidentiality::mnpi(wall),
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
    // Excessive nesting depth refused.
    let deep = format!(
        "{}{}",
        "[".repeat(MAX_JSON_DEPTH + 2),
        "]".repeat(MAX_JSON_DEPTH + 2)
    );
    assert!(parse_json(&deep).is_err());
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
        .arg("--list-clusters")
        .output()
        .expect("run fmine-mcp --read-only --list-clusters");
    assert!(list_out.status.success());
    let list_json = parse_json(std::str::from_utf8(&list_out.stdout).expect("utf8")).expect("json");
    let clusters = list_json
        .get("clusters")
        .and_then(JsonValue::as_array)
        .expect("clusters array");
    assert!(!clusters.is_empty());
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
}
