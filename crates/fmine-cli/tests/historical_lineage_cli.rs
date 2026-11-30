#![allow(clippy::expect_used, clippy::unwrap_used)]
//! Live compiled-binary `fmine claim trace` integration test over a running `fmined` Unix socket
//! (`bd-sa9g`).

#[cfg(unix)]
mod unix_e2e {
    use std::fs;
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::{Arc, Mutex};
    use std::thread;

    use fmine_claim::Confidentiality;
    use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor};
    use fmine_core::hash::sha256;
    use fmine_ledger::batch::{DeltaBatch, DeltaKind, DeltaOp, FMT_LEDGER_V2};
    use fmine_projection::lineage::{
        LineageNodeKind, LineageNodeSpec, LineageStatus, LineageStore, encode_node, node_key,
    };
    use fmine_projection::projection::Projection;
    use fmine_runtime::region::Role;
    use fmine_service::config::NodeConfig;
    use fmine_service::node::FminedNode;
    use fmine_service::socket::{FminedClient, FminedServer};

    struct TempDirGuard(PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn commit_nodes(
        node: &mut FminedNode,
        cell: &str,
        specs: &[(LineageNodeSpec, DeltaKind)],
    ) -> fmine_service::node::CommitReceipt {
        let lease = node.active_leases()[cell].clone();
        let seq = node.ledger().committed_count(cell).expect("cnt");
        let prev_hash = node.ledger().head_hash(cell).expect("head");
        let mut deltas: Vec<DeltaOp> = specs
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

    #[test]
    fn test_built_fmine_binary_reads_pinned_historical_lineage_and_stays_invariant_after_supersession()
     {
        let dir = std::env::temp_dir().join(format!("fm-sa9g-cli-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");
        let _guard = TempDirGuard(dir.clone());
        let sock = dir.join("f.sock");

        let cell = "CELL-PUB-CLI";
        let mut cfg = NodeConfig::new("node-sa9g-cli", Role::Site, dir.join("data")).expect("cfg");
        cfg.socket_path = sock.clone();
        cfg.cells = vec![cell.to_string()];
        cfg.persist_segments = true;

        let mut node = FminedNode::boot(cfg, 1_000).expect("boot");
        node.admit_lineage_cell(cell, Confidentiality::public());
        let store = LineageStore::open(dir.join("lineage.db")).expect("open LineageStore");
        node.attach_lineage_projection(Projection::open(store).expect("open Projection"));

        // seq 0: leaf assay A0; seq 1: claim C1 -> A0.
        commit_nodes(
            &mut node,
            cell,
            &[(
                LineageNodeSpec {
                    node_id: "assay_0".to_string(),
                    kind: LineageNodeKind::Assay,
                    available_at_ns: 100,
                    status: LineageStatus::Active,
                    parents: Vec::new(),
                },
                DeltaKind::Put,
            )],
        );
        let r1 = commit_nodes(
            &mut node,
            cell,
            &[(
                LineageNodeSpec {
                    node_id: "clm_hist_1".to_string(),
                    kind: LineageNodeKind::Claim,
                    available_at_ns: 200,
                    status: LineageStatus::Active,
                    parents: vec!["assay_0".to_string()],
                },
                DeltaKind::Put,
            )],
        );
        node.catch_up_lineage_cell(cell).expect("catch up seq 0..1");

        let anchor_head = r1.batch_digest.to_hex();
        let shared = Arc::new(Mutex::new(node));
        let server = FminedServer::bind(Arc::clone(&shared)).expect("bind socket");
        let handle = thread::spawn(move || server.serve_until_shutdown().expect("serve"));

        let run_cli = || {
            Command::new(env!("CARGO_BIN_EXE_fmine"))
                .args([
                    "--json",
                    "claim",
                    "trace",
                    "clm_hist_1",
                    "--socket",
                    sock.to_str().expect("sock utf8"),
                    "--cell",
                    cell,
                    "--as-of-seq",
                    "1",
                    "--anchor-applied",
                    "2",
                    "--anchor-head",
                    &anchor_head,
                ])
                .output()
                .expect("exec built fmine binary")
        };

        let before = run_cli();
        assert!(
            before.status.success(),
            "stderr={}",
            String::from_utf8_lossy(&before.stderr)
        );
        let before_stdout = String::from_utf8(before.stdout).expect("utf8");
        assert!(before_stdout.contains("\"schema\":\"fmine.claim.trace.historical.v1\""));
        assert!(before_stdout.contains("\"leaf_ancestry\":[\"assay_0\"]"));
        assert!(before_stdout.contains("\"reserve_disclosure_claim\":false"));

        // Append replacement evidence (seq 2: assay_1; seq 3: supersede clm_hist_1 -> assay_1).
        {
            let mut n = shared.lock().expect("lock");
            commit_nodes(
                &mut n,
                cell,
                &[(
                    LineageNodeSpec {
                        node_id: "assay_1".to_string(),
                        kind: LineageNodeKind::Assay,
                        available_at_ns: 300,
                        status: LineageStatus::Active,
                        parents: Vec::new(),
                    },
                    DeltaKind::Put,
                )],
            );
            commit_nodes(
                &mut n,
                cell,
                &[(
                    LineageNodeSpec {
                        node_id: "clm_hist_1".to_string(),
                        kind: LineageNodeKind::Claim,
                        available_at_ns: 400,
                        status: LineageStatus::Active,
                        parents: vec!["assay_1".to_string()],
                    },
                    DeltaKind::Supersede,
                )],
            );
            n.catch_up_lineage_cell(cell).expect("catch up seq 2..3");
        }

        // Re-running against the pinned retained anchor (applied=2, seq=1) must be byte-identical.
        let after = run_cli();
        assert!(after.status.success());
        let after_stdout = String::from_utf8(after.stdout).expect("utf8");
        assert_eq!(
            before_stdout, after_stdout,
            "pinned historical claim trace must remain byte-identical after supersession"
        );

        let _ = FminedClient::send_request(&sock, "{\"op\":\"shutdown\"}");
        handle.join().expect("server thread join");
    }
}
