#![allow(clippy::expect_used, clippy::unwrap_used)]
//! End-to-end verification of `bd-sa9g`: pinned read-only historical claim lineage over live
//! `fmined` + `fmine-cli` + `fmine-mcp`, cross-checked against an independent pure-Rust reference
//! evaluator, with wall-isolation, anchor-barrier, supersession-invariance, and zero-write proofs.

#[cfg(all(unix, not(target_arch = "wasm32")))]
mod sa9g_e2e {
    use std::collections::{BTreeMap, BTreeSet, VecDeque};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use std::thread;

    use fmine_authz::macaroon::{
        Caveat, FmKeyRing, KeyId, PrincipalKind, SecretKey, encode_macaroon,
    };
    use fmine_claim::{Confidentiality, LabelRegistry};
    use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor};
    use fmine_core::hash::{Digest32, blake3_hash, sha256};
    use fmine_evidence::{Refusal, RefusalCode};
    use fmine_ledger::batch::{DeltaBatch, DeltaKind, DeltaOp, FMT_LEDGER_V2};
    use fmine_mcp::catalog::load_workspace_mcp_catalog;
    use fmine_mcp::json::{JsonValue, parse_json};
    use fmine_mcp::server::{
        McpServer, McpServerConfig, SubprocessFmineExecutor, ToolExecutor, ToolInvocationOutput,
        validate_fmt_env_1_json, validate_safe_cli_args,
    };
    use fmine_projection::lineage::{
        HistoricalNodeView, LineageNodeKind, LineageNodeSpec, LineageStatus, encode_node, node_key,
    };
    use fmine_runtime::region::{RegionKind, Role};
    use fmine_runtime::supervise::Child;
    use fmine_service::config::NodeConfig;
    use fmine_service::node::FminedNode;
    use fmine_service::socket::{FminedClient, FminedServer};

    struct TempDirGuard(PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("workspace root")
            .to_path_buf()
    }

    /// Independent pure-Rust reference evaluator for `lineage_as_of_seq` (shares zero query code
    /// with `LineageStore` or `historical_read`).
    struct ReferenceHistory {
        commits: Vec<(u64, LineageNodeSpec)>,
    }

    struct ReferenceEval {
        nodes: BTreeMap<String, HistoricalNodeView>,
        edges: BTreeSet<(String, String)>,
        leaf_ancestry: BTreeSet<String>,
        missing_parents: BTreeSet<String>,
        digest_hex: String,
    }

    impl ReferenceHistory {
        fn new() -> Self {
            Self {
                commits: Vec::new(),
            }
        }

        fn record(&mut self, seq: u64, spec: LineageNodeSpec) {
            self.commits.push((seq, spec));
        }

        fn evaluate(&self, cell_id: &str, root_id: &str, as_of_seq: u64) -> ReferenceEval {
            let mut latest: BTreeMap<String, (u64, LineageNodeSpec)> = BTreeMap::new();
            for (seq, spec) in &self.commits {
                if *seq <= as_of_seq {
                    latest.insert(spec.node_id.clone(), (*seq, spec.clone()));
                }
            }

            let mut nodes = BTreeMap::new();
            let mut edges = BTreeSet::new();
            let mut missing_parents = BTreeSet::new();
            let mut leaf_ancestry = BTreeSet::new();
            let mut q = VecDeque::new();

            let (root_seq, root_spec) = latest.get(root_id).expect("root exists in ref").clone();
            nodes.insert(
                root_id.to_string(),
                HistoricalNodeView {
                    seq: root_seq,
                    kind: root_spec.kind,
                    available_at_ns: root_spec.available_at_ns,
                    status: root_spec.status,
                },
            );
            q.push_back(root_id.to_string());

            while let Some(cur) = q.pop_front() {
                let (_, cur_spec) = latest.get(&cur).expect("node exists").clone();
                if cur_spec.parents.is_empty() {
                    leaf_ancestry.insert(cur.clone());
                }
                for p in &cur_spec.parents {
                    if let Some((p_seq, p_spec)) = latest.get(p) {
                        edges.insert((cur.clone(), p.clone()));
                        if !nodes.contains_key(p) {
                            nodes.insert(
                                p.clone(),
                                HistoricalNodeView {
                                    seq: *p_seq,
                                    kind: p_spec.kind,
                                    available_at_ns: p_spec.available_at_ns,
                                    status: p_spec.status,
                                },
                            );
                            q.push_back(p.clone());
                        }
                    } else {
                        missing_parents.insert(p.clone());
                    }
                }
            }

            // Recompute canonical Q3 digest independently (`fmine:lineage:q3:v1\0` wire spec).
            fn put_s(buf: &mut Vec<u8>, s: &str) {
                buf.extend_from_slice(&(s.len() as u32).to_le_bytes());
                buf.extend_from_slice(s.as_bytes());
            }
            let mut buf = Vec::with_capacity(256);
            buf.extend_from_slice(b"fmine:lineage:q3:v1\0");
            put_s(&mut buf, cell_id);
            put_s(&mut buf, root_id);
            buf.extend_from_slice(&as_of_seq.to_le_bytes());
            buf.extend_from_slice(&(nodes.len() as u32).to_le_bytes());
            for (id, v) in &nodes {
                put_s(&mut buf, id);
                buf.extend_from_slice(&v.seq.to_le_bytes());
                buf.push(v.kind as u8);
                buf.extend_from_slice(&v.available_at_ns.to_le_bytes());
                buf.push(v.status as u8);
            }
            buf.extend_from_slice(&(edges.len() as u32).to_le_bytes());
            for (c, p) in &edges {
                put_s(&mut buf, c);
                put_s(&mut buf, p);
            }
            buf.extend_from_slice(&(missing_parents.len() as u32).to_le_bytes());
            for m in &missing_parents {
                put_s(&mut buf, m);
            }
            let digest_hex = blake3_hash(&buf).to_hex();

            ReferenceEval {
                nodes,
                edges,
                leaf_ancestry,
                missing_parents,
                digest_hex,
            }
        }
    }

    /// In-process `ToolExecutor` invoking `fmine_cli::parse_args` + `fmine_cli::execute` directly,
    /// enforcing the exact `validate_safe_cli_args` and `validate_fmt_env_1_json` MCP guards.
    struct InProcessCliExecutor;
    impl ToolExecutor for InProcessCliExecutor {
        fn invoke(
            &self,
            verb_path: &str,
            args: &[String],
            workspace_root: &Path,
        ) -> Result<ToolInvocationOutput, Refusal> {
            validate_safe_cli_args(args)?;
            let mut argv: Vec<String> = vec!["--json".to_string()];
            argv.extend(verb_path.split(' ').map(str::to_string));
            argv.extend(args.iter().cloned());
            let (cmd, _fmt, root) = fmine_cli::parse_args(&argv, workspace_root)
                .map_err(|e| Refusal::new(RefusalCode::OutsidePhysicalDomain109, e))?;
            let env = fmine_cli::execute_command(&cmd, &root);
            let json = parse_json(&env.to_json())?;
            validate_fmt_env_1_json(&json)?;
            Ok(ToolInvocationOutput {
                exit_code: i32::from(env.exit_code),
                envelope: json,
            })
        }
    }

    fn commit_lineage(
        node: &mut FminedNode,
        cell: &str,
        items: &[(LineageNodeSpec, DeltaKind)],
    ) -> fmine_service::node::CommitReceipt {
        let lease = node.active_leases()[cell].clone();
        let seq = node.ledger().committed_count(cell).expect("cnt");
        let prev_hash = node.ledger().head_hash(cell).expect("head");
        let mut deltas: Vec<DeltaOp> = items
            .iter()
            .map(|(spec, kind)| DeltaOp::new(node_key(&spec.node_id), *kind, encode_node(spec)))
            .collect();
        deltas.sort_by(|a, b| a.key.cmp(&b.key));
        let batch = DeltaBatch {
            format_version: FMT_LEDGER_V2,
            cell_id: cell.to_string(),
            epoch: lease.epoch,
            seq,
            prev_hash,
            anchor: LedgerAnchor {
                format_version: FMT_ANCHOR_V1,
                cell_id: cell.to_string(),
                ledger_epoch: lease.epoch,
                commit_sequence: seq,
                adapter_registry_epoch: 1,
                schema_epoch: 1,
                policy_epoch: 1,
                privacy_epoch: 1,
                residency_epoch: 1,
                state_root: sha256(format!("{cell}:{seq}").as_bytes()),
            },
            deltas,
            witnesses: Vec::new(),
            cross_cell_refs: Vec::new(),
        };
        node.commit_batch(&lease, batch, 10_000 + seq)
            .expect("commit lineage batch")
    }

    fn cli_call(args: &[&str], root: &Path) -> fmine_cli::Envelope {
        let owned: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
        let (cmd, _fmt, ws) = fmine_cli::parse_args(&owned, root).expect("parse cli args");
        fmine_cli::execute_command(&cmd, &ws)
    }

    fn assert_inv002_all_false(env: &JsonValue) {
        let flags = env
            .get("flags")
            .and_then(JsonValue::as_object)
            .expect("flags object");
        for name in [
            "reserve_disclosure_claim",
            "execution_authorized",
            "geotechnical_signoff",
            "regulatory_compliance_claim",
        ] {
            assert_eq!(
                flags.get(name).and_then(JsonValue::as_bool),
                Some(false),
                "INV-002 flag {name} must be false"
            );
        }
    }

    fn assert_payload_matches_ref(
        payload: &JsonValue,
        expected: &ReferenceEval,
        anchor_head: &str,
    ) {
        assert_eq!(
            payload.get("schema").and_then(JsonValue::as_str),
            Some("fmine.claim.trace.historical.v1")
        );
        assert_eq!(
            payload.get("lineage_digest").and_then(JsonValue::as_str),
            Some(expected.digest_hex.as_str())
        );
        assert_eq!(
            payload
                .get("anchor")
                .and_then(|a| a.get("head"))
                .and_then(JsonValue::as_str),
            Some(anchor_head)
        );
        let got_leaves: BTreeSet<String> = payload
            .get("leaf_ancestry")
            .and_then(JsonValue::as_array)
            .expect("leaf_ancestry")
            .iter()
            .map(|v| v.as_str().expect("leaf str").to_string())
            .collect();
        assert_eq!(got_leaves, expected.leaf_ancestry);

        let got_missing: BTreeSet<String> = payload
            .get("missing_parents")
            .and_then(JsonValue::as_array)
            .expect("missing_parents")
            .iter()
            .map(|v| v.as_str().expect("missing str").to_string())
            .collect();
        assert_eq!(got_missing, expected.missing_parents);

        let got_edges: BTreeSet<(String, String)> = payload
            .get("edges")
            .and_then(JsonValue::as_array)
            .expect("edges")
            .iter()
            .map(|e| {
                let arr = e.as_array().expect("edge pair");
                (
                    arr[0].as_str().expect("c").to_string(),
                    arr[1].as_str().expect("p").to_string(),
                )
            })
            .collect();
        assert_eq!(got_edges, expected.edges);
        assert_eq!(
            payload.get("node_count").and_then(JsonValue::as_i64),
            Some(expected.nodes.len() as i64)
        );
    }

    fn locate_built_fmine_bin() -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?;
        let dir = exe.parent()?;
        if dir.file_name().and_then(|n| n.to_str()) == Some("deps") {
            let candidate = dir.parent()?.join("fmine");
            return candidate.is_file().then_some(candidate);
        }
        if dir.file_name().and_then(|n| n.to_str()) == Some("out") {
            let build_dir = dir.ancestors().nth(3)?;
            if build_dir.file_name().and_then(|n| n.to_str()) == Some("build") {
                let candidate = build_dir.parent()?.join("fmine");
                return candidate.is_file().then_some(candidate);
            }
        }
        let sibling = dir.join("fmine");
        sibling.is_file().then_some(sibling)
    }

    #[test]
    fn test_bd_sa9g_historical_lineage_cli_mcp_supersession_walls_and_zero_writes() {
        let root = workspace_root();
        let dir = std::env::temp_dir().join(format!("fm-sa9g-ver-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");
        let _guard = TempDirGuard(dir.clone());
        let sock = dir.join("f.sock");
        let sock_str = sock.to_str().expect("sock utf8");

        let pub_cell = "CELL-PUB-HIST";
        let mnpi_cell = "CELL-MNPI-HIST";
        let jv_cell = "CELL-JV-HIST";
        let stale_cell = "CELL-STALE-HIST";

        let mut cfg = NodeConfig::new("node-sa9g", Role::Site, dir.join("data")).expect("cfg");
        cfg.socket_path = sock.clone();
        cfg.cells = vec![
            pub_cell.to_string(),
            mnpi_cell.to_string(),
            jv_cell.to_string(),
            stale_cell.to_string(),
        ];
        cfg.persist_segments = true;

        let mut node = FminedNode::boot(cfg, 1_000).expect("boot");

        let labels = LabelRegistry::new(["NGM"], ["W-EXPL-01"]).expect("labels");
        let mnpi_wall = labels.wall("W-EXPL-01").expect("wall");
        let venture = labels.venture("NGM").expect("venture");

        let keyring = FmKeyRing::new(
            KeyId::new("k-active").expect("kid"),
            SecretKey::from_bytes([0x41; 32], "active").expect("key"),
            KeyId::new("k-retired").expect("kid"),
            SecretKey::from_bytes([0x42; 32], "retired").expect("key"),
        )
        .expect("keyring");
        let mnpi_now =
            fmine_runtime::WallClock::now_ns(&fmine_runtime::HostWallClock).expect("clock");
        let mnpi_mac = keyring
            .mint(
                "tok-mnpi-1",
                "fmined-sa9g",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Human,
                        id: "qp-reviewer-1".to_string(),
                    },
                    Caveat::Scope("internal_read".to_string()),
                    Caveat::MnpiWall("W-EXPL-01".to_string()),
                    Caveat::IssuedAtNs(mnpi_now - 60_000_000_000),
                    Caveat::ExpiresAtNs(mnpi_now + 3_600_000_000_000),
                ],
            )
            .expect("mint mnpi macaroon");
        let mnpi_tok_path = dir.join("mnpi.mac");
        fs::write(&mnpi_tok_path, encode_macaroon(&mnpi_mac).expect("encode")).expect("write mac");

        node.set_authz_keyring(keyring, labels);
        node.admit_lineage_cell(pub_cell, Confidentiality::public());
        node.admit_lineage_cell(mnpi_cell, Confidentiality::mnpi(mnpi_wall));
        node.admit_lineage_cell(jv_cell, Confidentiality::venture(venture));
        node.admit_lineage_cell(stale_cell, Confidentiality::public());

        node.attach_lineage_projection_at(dir.join("lineage.db"))
            .expect("attach LineageStore");

        // Build public historical DAG with a leaf, an intermediate model, a missing parent, and a root claim.
        let mut ref_hist = ReferenceHistory::new();
        let s0_leaf = LineageNodeSpec {
            node_id: "assay_leaf_v0".to_string(),
            kind: LineageNodeKind::Assay,
            available_at_ns: 100,
            status: LineageStatus::Active,
            parents: Vec::new(),
        };
        let s0_dangling = LineageNodeSpec {
            node_id: "model_with_gap".to_string(),
            kind: LineageNodeKind::Model,
            available_at_ns: 150,
            status: LineageStatus::Active,
            parents: vec!["assay_leaf_v0".to_string(), "missing_parent_x".to_string()],
        };
        let s1_claim = LineageNodeSpec {
            node_id: "clm_report_1".to_string(),
            kind: LineageNodeKind::Claim,
            available_at_ns: 200,
            status: LineageStatus::Active,
            parents: vec!["model_with_gap".to_string()],
        };

        commit_lineage(
            &mut node,
            pub_cell,
            &[
                (s0_leaf.clone(), DeltaKind::Put),
                (s0_dangling.clone(), DeltaKind::Put),
            ],
        );
        ref_hist.record(0, s0_leaf);
        ref_hist.record(0, s0_dangling);

        let r1 = commit_lineage(&mut node, pub_cell, &[(s1_claim.clone(), DeltaKind::Put)]);
        ref_hist.record(1, s1_claim);
        let anchor_v1_head = r1.batch_digest.to_hex();
        node.catch_up_lineage_cell(pub_cell).expect("catch up pub");

        // Populate walled MNPI cell and JV cell.
        let mnpi_r0 = commit_lineage(
            &mut node,
            mnpi_cell,
            &[(
                LineageNodeSpec {
                    node_id: "mnpi_secret_claim".to_string(),
                    kind: LineageNodeKind::Claim,
                    available_at_ns: 500,
                    status: LineageStatus::Active,
                    parents: Vec::new(),
                },
                DeltaKind::Put,
            )],
        );
        node.catch_up_lineage_cell(mnpi_cell)
            .expect("catch up mnpi");
        let jv_r0 = commit_lineage(
            &mut node,
            jv_cell,
            &[(
                LineageNodeSpec {
                    node_id: "jv_partner_claim".to_string(),
                    kind: LineageNodeKind::Claim,
                    available_at_ns: 500,
                    status: LineageStatus::Active,
                    parents: Vec::new(),
                },
                DeltaKind::Put,
            )],
        );
        node.catch_up_lineage_cell(jv_cell).expect("catch up jv");

        // Populate stale_cell with 2 ledger batches, but ONLY project batch 0 (incomplete mark!).
        commit_lineage(
            &mut node,
            stale_cell,
            &[(
                LineageNodeSpec {
                    node_id: "stale_n0".to_string(),
                    kind: LineageNodeKind::Assay,
                    available_at_ns: 100,
                    status: LineageStatus::Active,
                    parents: Vec::new(),
                },
                DeltaKind::Put,
            )],
        );
        node.catch_up_lineage_cell(stale_cell)
            .expect("catch up stale seq 0 only");
        let stale_r1 = commit_lineage(
            &mut node,
            stale_cell,
            &[(
                LineageNodeSpec {
                    node_id: "stale_n1".to_string(),
                    kind: LineageNodeKind::Claim,
                    available_at_ns: 200,
                    status: LineageStatus::Active,
                    parents: vec!["stale_n0".to_string()],
                },
                DeltaKind::Put,
            )],
        );
        let stale_head = stale_r1.batch_digest.to_hex();

        let seg_path = node
            .segment_path(pub_cell)
            .expect("pub segment path")
            .to_path_buf();
        let seg_hash_before_v1 = sha256(&fs::read(&seg_path).expect("read seg"));

        let shared = Arc::new(Mutex::new(node));
        let server = FminedServer::bind(Arc::clone(&shared)).expect("bind");
        let handle = thread::spawn(move || server.serve_until_shutdown().expect("serve"));

        // 1. Pre-supersession CLI read at retained anchor (applied=2, seq=1).
        let env_pre = cli_call(
            &[
                "--json",
                "claim",
                "trace",
                "clm_report_1",
                "--socket",
                sock_str,
                "--cell",
                pub_cell,
                "--as-of-seq",
                "1",
                "--anchor-applied",
                "2",
                "--anchor-head",
                &anchor_v1_head,
            ],
            &root,
        );
        assert_eq!(env_pre.exit_code, 0, "pre env={}", env_pre.to_json());
        let pre_json = parse_json(&env_pre.to_json()).expect("parse pre");
        assert_inv002_all_false(&pre_json);
        let ref_pre = ref_hist.evaluate(pub_cell, "clm_report_1", 1);
        assert_eq!(
            ref_pre.missing_parents,
            BTreeSet::from(["missing_parent_x".to_string()])
        );
        assert_eq!(
            ref_pre.leaf_ancestry,
            BTreeSet::from(["assay_leaf_v0".to_string()])
        );
        assert_payload_matches_ref(
            pre_json.get("payload").expect("payload"),
            &ref_pre,
            &anchor_v1_head,
        );
        // Verify node.parents includes declared missing parents so callers know which node has the gap
        // and node.parents.is_empty() matches leaf_ancestry membership exactly.
        let model_gap_parents: BTreeSet<String> = pre_json
            .get("payload")
            .and_then(|p| p.get("nodes"))
            .and_then(JsonValue::as_array)
            .expect("nodes array")
            .iter()
            .find(|n| n.get("node_id").and_then(JsonValue::as_str) == Some("model_with_gap"))
            .expect("model_with_gap node")
            .get("parents")
            .and_then(JsonValue::as_array)
            .expect("model_with_gap parents")
            .iter()
            .map(|v| v.as_str().expect("parent str").to_string())
            .collect();
        assert_eq!(
            model_gap_parents,
            BTreeSet::from(["assay_leaf_v0".to_string(), "missing_parent_x".to_string(),]),
            "node.parents must expose declared missing parents alongside resolved parents"
        );

        // Verify zero authority writes during pre-supersession read.
        assert_eq!(
            sha256(&fs::read(&seg_path).expect("read seg")),
            seg_hash_before_v1,
            "read must cause zero authority segment writes"
        );

        // 2. Append replacement evidence (superseding clm_report_1 with assay_leaf_v2) & catch up!
        let anchor_v2_head = {
            let mut n = shared.lock().expect("lock");
            let s2_leaf = LineageNodeSpec {
                node_id: "assay_leaf_v2".to_string(),
                kind: LineageNodeKind::Assay,
                available_at_ns: 300,
                status: LineageStatus::Active,
                parents: Vec::new(),
            };
            let s3_sup = LineageNodeSpec {
                node_id: "clm_report_1".to_string(),
                kind: LineageNodeKind::Claim,
                available_at_ns: 400,
                status: LineageStatus::Active,
                parents: vec!["assay_leaf_v2".to_string()],
            };
            commit_lineage(&mut n, pub_cell, &[(s2_leaf.clone(), DeltaKind::Put)]);
            ref_hist.record(2, s2_leaf);
            let r3 = commit_lineage(&mut n, pub_cell, &[(s3_sup.clone(), DeltaKind::Supersede)]);
            ref_hist.record(3, s3_sup);
            n.catch_up_lineage_cell(pub_cell)
                .expect("catch up seq 2..3");
            r3.batch_digest.to_hex()
        };

        let seg_hash_after_v2 = sha256(&fs::read(&seg_path).expect("read seg v2"));
        let ledger_head_after_v2: Digest32 = {
            let n = shared.lock().expect("lock");
            n.ledger().head_hash(pub_cell).expect("head")
        };

        // 3. Post-supersession replay against the OLD retained anchor (applied=2, seq=1) must stay
        //    bit-for-bit identical to pre-supersession output!
        let env_post_old_anchor = cli_call(
            &[
                "--json",
                "claim",
                "trace",
                "clm_report_1",
                "--socket",
                sock_str,
                "--cell",
                pub_cell,
                "--as-of-seq",
                "1",
                "--anchor-applied",
                "2",
                "--anchor-head",
                &anchor_v1_head,
            ],
            &root,
        );
        assert_eq!(
            env_post_old_anchor.to_json(),
            env_pre.to_json(),
            "earlier historical trace must remain bit-for-bit invariant after supersession"
        );

        // 4. Query against the NEW retained anchor (applied=4, seq=3) returns post-supersession graph.
        let env_post_new_anchor = cli_call(
            &[
                "--json",
                "claim",
                "trace",
                "clm_report_1",
                "--socket",
                sock_str,
                "--cell",
                pub_cell,
                "--as-of-seq",
                "3",
                "--anchor-applied",
                "4",
                "--anchor-head",
                &anchor_v2_head,
            ],
            &root,
        );
        assert_eq!(env_post_new_anchor.exit_code, 0);
        let post_new_json = parse_json(&env_post_new_anchor.to_json()).expect("parse post new");
        assert_inv002_all_false(&post_new_json);
        let ref_post = ref_hist.evaluate(pub_cell, "clm_report_1", 3);
        assert_eq!(
            ref_post.leaf_ancestry,
            BTreeSet::from(["assay_leaf_v2".to_string()])
        );
        assert!(ref_post.missing_parents.is_empty());
        assert_payload_matches_ref(
            post_new_json.get("payload").expect("payload"),
            &ref_post,
            &anchor_v2_head,
        );

        // 5. Generated MCP server path (`fmine_claim_trace`) with identical authorization.
        let catalog = load_workspace_mcp_catalog(&root).expect("load MCP catalog");
        let mcp_cfg = McpServerConfig::public_read_only(root.clone());
        let mcp_args = vec![
            "clm_report_1".to_string(),
            "--socket".to_string(),
            sock_str.to_string(),
            "--cell".to_string(),
            pub_cell.to_string(),
            "--as-of-seq".to_string(),
            "1".to_string(),
            "--anchor-applied".to_string(),
            "2".to_string(),
            "--anchor-head".to_string(),
            anchor_v1_head.clone(),
        ];
        let mcp_req = format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{{\"name\":\"fmine_claim_trace\",\"arguments\":{{\"args\":[{}]}}}}}}",
            mcp_args
                .iter()
                .map(|a| format!("\"{}\"", a.replace('\\', "\\\\").replace('"', "\\\"")))
                .collect::<Vec<_>>()
                .join(",")
        );
        let mcp_inproc =
            McpServer::new(catalog.clone(), mcp_cfg.clone(), InProcessCliExecutor).expect("mcp");
        let mcp_reply = mcp_inproc.handle_message(&mcp_req).expect("mcp reply");
        let mcp_resp = parse_json(&mcp_reply).expect("parse mcp json");
        let mcp_env = mcp_resp
            .get("result")
            .and_then(|r| r.get("structuredContent"))
            .expect("MCP structuredContent");
        assert_inv002_all_false(mcp_env);
        assert_payload_matches_ref(
            mcp_env.get("payload").expect("mcp payload"),
            &ref_pre,
            &anchor_v1_head,
        );

        // Also test live `SubprocessFmineExecutor` against the real built `fmine` binary if present.
        if let Some(fmine_bin) = locate_built_fmine_bin() {
            let mcp_sub = McpServer::new(
                catalog.clone(),
                mcp_cfg.clone(),
                SubprocessFmineExecutor::new(fmine_bin),
            )
            .expect("mcp subprocess");
            let sub_reply = mcp_sub.handle_message(&mcp_req).expect("sub reply");
            let sub_resp = parse_json(&sub_reply).expect("parse sub json");
            assert_eq!(
                sub_resp, mcp_resp,
                "live SubprocessFmineExecutor MCP output must match in-process CLI identically"
            );
        }

        // 6. Failure barriers: future seq, forged anchor head, stale projection mark, malformed cell.
        let future_env = cli_call(
            &[
                "--json",
                "claim",
                "trace",
                "clm_report_1",
                "--socket",
                sock_str,
                "--cell",
                pub_cell,
                "--as-of-seq",
                "2",
                "--anchor-applied",
                "2",
                "--anchor-head",
                &anchor_v1_head,
            ],
            &root,
        );
        assert_eq!(future_env.exit_code, 6);
        assert_eq!(
            future_env.refusal.as_ref().map(|r| r.code),
            Some("FMINE-REF-502")
        );

        let bad_head = "0".repeat(64);
        let forged_env = cli_call(
            &[
                "--json",
                "claim",
                "trace",
                "clm_report_1",
                "--socket",
                sock_str,
                "--cell",
                pub_cell,
                "--as-of-seq",
                "1",
                "--anchor-applied",
                "2",
                "--anchor-head",
                &bad_head,
            ],
            &root,
        );
        assert_eq!(forged_env.exit_code, 8);
        assert_eq!(
            forged_env.refusal.as_ref().map(|r| r.code),
            Some("FMINE-REF-505")
        );

        let stale_env = cli_call(
            &[
                "--json",
                "claim",
                "trace",
                "stale_n1",
                "--socket",
                sock_str,
                "--cell",
                stale_cell,
                "--as-of-seq",
                "1",
                "--anchor-applied",
                "2",
                "--anchor-head",
                &stale_head,
            ],
            &root,
        );
        assert_eq!(stale_env.exit_code, 6);
        assert_eq!(
            stale_env.refusal.as_ref().map(|r| r.code),
            Some("FMINE-REF-502")
        );

        let malformed_env = cli_call(
            &[
                "--json",
                "claim",
                "trace",
                "clm_report_1",
                "--socket",
                sock_str,
                "--cell",
                "../escape",
                "--as-of-seq",
                "0",
                "--anchor-applied",
                "1",
                "--anchor-head",
                &anchor_v1_head,
            ],
            &root,
        );
        assert_eq!(malformed_env.exit_code, 3);
        assert_eq!(
            malformed_env.refusal.as_ref().map(|r| r.code),
            Some("FMINE-REF-109")
        );

        // 7. Wall isolation: cross-wall reads return bit-identical refusals for existing vs missing
        //    nodes and leak zero identifiers, counts, or existence; authorized macaroon succeeds on CLI;
        //    MCP blocks `--clearance-token` escalation!
        let mnpi_head = mnpi_r0.batch_digest.to_hex();
        let mnpi_existing = cli_call(
            &[
                "--json",
                "claim",
                "trace",
                "mnpi_secret_claim",
                "--socket",
                sock_str,
                "--cell",
                mnpi_cell,
                "--as-of-seq",
                "0",
                "--anchor-applied",
                "1",
                "--anchor-head",
                &mnpi_head,
            ],
            &root,
        );
        let mnpi_missing = cli_call(
            &[
                "--json",
                "claim",
                "trace",
                "does_not_exist_at_all",
                "--socket",
                sock_str,
                "--cell",
                mnpi_cell,
                "--as-of-seq",
                "999",
                "--anchor-applied",
                "999",
                "--anchor-head",
                &bad_head,
            ],
            &root,
        );
        assert_eq!(mnpi_existing.exit_code, 7);
        assert_eq!(
            mnpi_existing.refusal.as_ref().map(|r| r.code),
            Some("FMINE-REF-301")
        );
        assert_eq!(
            mnpi_existing.to_json(),
            mnpi_missing.to_json(),
            "cross-wall refusals must be bit-identical regardless of node existence or seq"
        );
        assert!(!mnpi_existing.to_json().contains("mnpi_secret_claim"));
        assert!(!mnpi_existing.to_json().contains(mnpi_cell));

        // Public caller probing a venture cell receives the exact same FMINE-REF-301 refusal
        // as MNPI/unadmitted cells (cannot even distinguish wall class without internal clearance).
        let jv_head = jv_r0.batch_digest.to_hex();
        let jv_public_denied = cli_call(
            &[
                "--json",
                "claim",
                "trace",
                "jv_partner_claim",
                "--socket",
                sock_str,
                "--cell",
                jv_cell,
                "--as-of-seq",
                "0",
                "--anchor-applied",
                "1",
                "--anchor-head",
                &jv_head,
            ],
            &root,
        );
        assert_eq!(jv_public_denied.exit_code, 7);
        assert_eq!(
            jv_public_denied.to_json(),
            mnpi_existing.to_json(),
            "public caller cannot distinguish MNPI vs venture cells"
        );
        assert!(!jv_public_denied.to_json().contains("jv_partner_claim"));

        // Internal caller lacking venture NGM receives FMINE-REF-302 (exit 7) with zero leakage.
        let jv_internal_denied = cli_call(
            &[
                "--json",
                "claim",
                "trace",
                "jv_partner_claim",
                "--socket",
                sock_str,
                "--cell",
                jv_cell,
                "--as-of-seq",
                "0",
                "--anchor-applied",
                "1",
                "--anchor-head",
                &jv_head,
                "--clearance-token",
                mnpi_tok_path.to_str().expect("tok path"),
                "--now-ns",
                "5000",
            ],
            &root,
        );
        assert_eq!(jv_internal_denied.exit_code, 7);
        assert_eq!(
            jv_internal_denied.refusal.as_ref().map(|r| r.code),
            Some("FMINE-REF-302")
        );
        assert!(!jv_internal_denied.to_json().contains("jv_partner_claim"));
        assert!(!jv_internal_denied.to_json().contains(jv_cell));

        // Authorized signed FMT-MAC-1 macaroon succeeds on CLI for MNPI cell.
        let mnpi_authed = cli_call(
            &[
                "--json",
                "claim",
                "trace",
                "mnpi_secret_claim",
                "--socket",
                sock_str,
                "--cell",
                mnpi_cell,
                "--as-of-seq",
                "0",
                "--anchor-applied",
                "1",
                "--anchor-head",
                &mnpi_head,
                "--clearance-token",
                mnpi_tok_path.to_str().expect("tok path"),
                "--now-ns",
                "5000",
            ],
            &root,
        );
        assert_eq!(mnpi_authed.exit_code, 0, "authed={}", mnpi_authed.to_json());
        assert!(mnpi_authed.to_json().contains("mnpi_secret_claim"));

        // MCP blocks caller from injecting `--clearance-token`.
        let mcp_escalate_req = format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{{\"name\":\"fmine_claim_trace\",\"arguments\":{{\"args\":[\"mnpi_secret_claim\",\"--socket\",\"{sock_str}\",\"--cell\",\"{mnpi_cell}\",\"--as-of-seq\",\"0\",\"--anchor-applied\",\"1\",\"--anchor-head\",\"{mnpi_head}\",\"--clearance-token\",\"{}\",\"--now-ns\",\"5000\"]}}}}}}",
            mnpi_tok_path.display()
        );
        let mcp_esc_reply = mcp_inproc
            .handle_message(&mcp_escalate_req)
            .expect("mcp escalate reply");
        let mcp_esc_resp = parse_json(&mcp_esc_reply).expect("parse mcp escalate");
        assert_eq!(
            mcp_esc_resp
                .get("result")
                .and_then(|r| r.get("isError"))
                .and_then(JsonValue::as_bool),
            Some(true)
        );
        assert_eq!(
            mcp_esc_resp
                .get("result")
                .and_then(|r| r.get("structuredContent"))
                .and_then(|s| s.get("refusal"))
                .and_then(|r| r.get("code"))
                .and_then(JsonValue::as_str),
            Some("FMINE-REF-109")
        );

        // 8. Unsupported daemon ops and malformed optional fields refuse fail-closed.
        let unsupported = FminedClient::send_request(&sock, "{\"op\":\"lineage_reverse_blast\"}")
            .expect("send unsupported op");
        assert!(unsupported.contains("\"ok\":false"));
        assert!(unsupported.contains("FMINE-REF-208"));

        let bogus_now_ns = FminedClient::send_request(
            &sock,
            &format!(
                "{{\"op\":\"claim_trace_historical\",\"cell_id\":\"{pub_cell}\",\"root_id\":\"clm_report_1\",\"as_of_seq\":1,\"anchor_applied\":2,\"anchor_head\":\"{anchor_v1_head}\",\"now_ns\":\"bogus\"}}"
            ),
        )
        .expect("send bogus now_ns");
        assert!(
            bogus_now_ns.contains("\"ok\":false") && bogus_now_ns.contains("FMINE-REF-109"),
            "malformed optional now_ns must refuse with FMINE-REF-109, got {bogus_now_ns}"
        );

        // 8b. ReadOnlyDegraded mode refuses writes (exit 4) while pinned historical lineage reads
        //     continue returning bit-identical answers!
        {
            let mut n = shared.lock().expect("lock");
            let writer = Child::keyed(RegionKind::LedgerWriter, stale_cell);
            for k in 0..6u64 {
                let _ = n.report_failure(&writer, 50_000 + k).expect("report fail");
            }
        }
        let degraded_write = FminedClient::send_request(
            &sock,
            &format!(
                "{{\"op\":\"commit\",\"cell_id\":\"{pub_cell}\",\"key\":\"k\",\"value\":\"v\"}}"
            ),
        )
        .expect("send degraded write");
        assert!(
            degraded_write.contains("\"exit_code\":4"),
            "degraded node must refuse writes with exit 4, got {degraded_write}"
        );
        let degraded_read = cli_call(
            &[
                "--json",
                "claim",
                "trace",
                "clm_report_1",
                "--socket",
                sock_str,
                "--cell",
                pub_cell,
                "--as-of-seq",
                "1",
                "--anchor-applied",
                "2",
                "--anchor-head",
                &anchor_v1_head,
            ],
            &root,
        );
        assert_eq!(
            degraded_read.to_json(),
            env_pre.to_json(),
            "pinned historical trace must remain available and bit-identical in ReadOnlyDegraded mode"
        );

        // 9. Zero authority writes across the entire read & negative-control battery.
        assert_eq!(
            sha256(&fs::read(&seg_path).expect("read seg final")),
            seg_hash_after_v2,
            "all historical trace reads and refusals must leave authority segment bytes untouched"
        );
        {
            let n = shared.lock().expect("lock");
            assert_eq!(
                n.ledger().head_hash(pub_cell).expect("head"),
                ledger_head_after_v2
            );
            assert_eq!(n.ledger().committed_count(pub_cell).expect("cnt"), 4);
        }

        // 10. Old unqualified `claim trace <id> --synthetic` output stays preserved!
        let syn_env = cli_call(
            &[
                "--json",
                "claim",
                "trace",
                "clm_invalid_check",
                "--synthetic",
            ],
            &root,
        );
        assert_eq!(syn_env.exit_code, 3);
        assert_eq!(
            syn_env.refusal.as_ref().map(|r| r.code),
            Some("FMINE-REF-201")
        );

        let _ = FminedClient::send_request(&sock, "{\"op\":\"shutdown\"}");
        handle.join().expect("server thread join");
    }
}
