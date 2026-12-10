#![allow(clippy::expect_used, clippy::unwrap_used)]
//! Daemon lab tests for `fmined` (`BD-119`, plan §26.6–§26.7, §30.3):
//! 1. All four node roles (`site`, `regional`, `enterprise`, `relay`) compile their `AppSpec`,
//!    isolate role-specific regions (`Ingest` site-only, `FinanceBridge` enterprise-only), and
//!    enforce all four `INV-002` authority flags = `false`.
//! 2. Virtual-time supervisor restart-intensity tests prove:
//!    - 5 restarts in 60 s stay running; failures spaced > 60 s never falsely escalate;
//!    - 6th `LedgerWriter` failure escalates to `Outcome::ReadOnly`, stops all writers, revokes
//!      leases, and refuses writes/restarts with exit code `4`;
//!    - 6th `PeerSession` failure escalates to `Outcome::PeerStale`, isolating ONLY that peer
//!      while other peers and local authority writes keep running.
//! 3. Single-writer leases and monotonic fencing epochs (`PO-BED-1`), stale-epoch refusal,
//!    split-brain replica quarantine, and `fmine-lab` `check_po_bed_1_single_writer` oracle.
//! 4. Live Unix domain socket IPC persisting verified `FMT-SEG-1` segments,
//!    refusing duplicate bind on live socket, returning `exit_code: 4` in degraded mode, and
//!    cleaning up the socket on shutdown.
//! 5. Real compiled `fmined` binary execution (`--once-status` and invalid-role exit `2`).

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;

use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor};
use fmine_core::hash::sha256;
use fmine_lab::oracles::{LeaseEvent, check_po_bed_1_single_writer};
use fmine_ledger::batch::{DeltaBatch, DeltaKind, DeltaOp, FMT_LEDGER_V2};
use fmine_ledger::cell::AdmitOutcome;
use fmine_ledger::verify::verify_segment;
use fmine_runtime::region::{RegionKind, Role};
use fmine_runtime::supervise::{Child, Outcome, RESTARTS, WINDOW_NS};
use fmine_service::ServiceError;
use fmine_service::config::NodeConfig;
use fmine_service::node::{FminedNode, NodeMode};

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn temp_node_dir(tag: &str) -> TempDirGuard {
    let dir = std::env::temp_dir().join(format!("fmine-service-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");
    TempDirGuard(dir)
}

#[cfg(unix)]
fn temp_socket_dir(tag: &str) -> TempDirGuard {
    use std::os::unix::fs::DirBuilderExt;

    // The runner's temp root can be longer than the filesystem socket address limit.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("current time after Unix epoch")
        .as_nanos();
    let dir = PathBuf::from("/tmp").join(format!("fmine-{tag}-{}-{stamp}", std::process::id()));
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .expect("create private Unix socket directory");
    TempDirGuard(dir)
}

#[test]
fn test_all_four_roles_compile_appspec_isolate_regions_and_enforce_inv_002() {
    let guard = temp_node_dir("roles");

    for role in Role::ALL {
        let cfg = NodeConfig::new(
            format!("node-{role:?}").to_lowercase(),
            role,
            guard.0.join(format!("{role:?}")),
        )
        .expect("config");
        let node = FminedNode::boot(cfg, 1_000).expect("boot role");

        let running = node.supervisor().running();
        let has_ingest = running.iter().any(|c| c.region == RegionKind::Ingest);
        let has_finance = running
            .iter()
            .any(|c| c.region == RegionKind::FinanceBridge);
        assert_eq!(has_ingest, role == Role::Site, "Ingest must be Site-only");
        assert_eq!(
            has_finance,
            role == Role::Enterprise,
            "FinanceBridge must be Enterprise-only"
        );

        let status = node.status_json();
        assert!(status.contains("\"mode\":\"running\""), "{status}");
        assert!(
            status.contains("\"reserve_disclosure_claim\":false"),
            "{status}"
        );
        assert!(
            status.contains("\"execution_authorized\":false"),
            "{status}"
        );
        assert!(
            status.contains("\"geotechnical_signoff\":false"),
            "{status}"
        );
        assert!(
            status.contains("\"regulatory_compliance_claim\":false"),
            "{status}"
        );
    }
}

#[test]
fn test_supervisor_restart_intensity_escalates_writer_to_read_only_exit_4_and_isolates_stale_peer()
{
    let guard = temp_node_dir("supervise");

    // 1. Writer failures spaced > WINDOW_NS apart stay running; 6 within WINDOW_NS -> ReadOnly (exit 4).
    let mut cfg = NodeConfig::new("site-lumwana", Role::Site, guard.0.join("site")).expect("cfg");
    cfg.cells = vec![
        "CELL-SITE(lumwana)".to_string(),
        "CELL-FLOW(lumwana)".to_string(),
    ];
    cfg.peers = vec!["peer-ent".to_string(), "peer-reg".to_string()];
    let mut node = FminedNode::boot(cfg, 1_000).expect("boot");

    let writer_lum = Child::keyed(RegionKind::LedgerWriter, "CELL-SITE(lumwana)");
    let mut now = 10_000_000_000u64;

    // 3 failures spaced > 60s apart do NOT accumulate toward escalation.
    for _ in 0..3 {
        let out = node
            .report_failure(&writer_lum, now)
            .expect("spaced failure");
        assert!(matches!(out, Outcome::Restart { .. }));
        now += WINDOW_NS + 1_000_000;
    }
    assert_eq!(node.mode(), &NodeMode::Running);
    node.commit_put("CELL-SITE(lumwana)", "k/ok", b"v0".to_vec(), now)
        .expect("still writable after spaced restarts");

    // Now burst RESTARTS (5) failures within 60s -> all restart.
    for i in 0..RESTARTS {
        let out = node
            .report_failure(&writer_lum, now + (i as u64 + 1) * 1_000_000)
            .expect("burst restart");
        assert!(matches!(out, Outcome::Restart { .. }));
    }
    assert_eq!(node.mode(), &NodeMode::Running);

    // 6th failure within 60s -> escalates to ReadOnly, stops ALL ledger writers, revokes leases!
    let escalate_ns = now + (RESTARTS as u64 + 1) * 1_000_000;
    let escalated = node
        .report_failure(&writer_lum, escalate_ns)
        .expect("escalate");
    assert!(
        matches!(
            &escalated,
            Outcome::ReadOnly { cell, stopped }
                if cell == "CELL-SITE(lumwana)" && stopped.len() == 2
        ),
        "expected ReadOnly stopping both writers, got {escalated:?}"
    );
    assert_eq!(
        node.mode(),
        &NodeMode::ReadOnlyDegraded {
            failed_cell: "CELL-SITE(lumwana)".to_string()
        }
    );
    assert!(node.active_leases().is_empty());

    // Every write / lease transfer / new cell registration refuses with exit code 4!
    let err_write = node
        .commit_put(
            "CELL-FLOW(lumwana)",
            "k/blocked",
            b"no".to_vec(),
            escalate_ns + 1,
        )
        .expect_err("write must refuse in degraded mode");
    assert_eq!(err_write.exit_code(), 4);
    assert!(matches!(err_write, ServiceError::ReadOnlyDegraded { .. }));

    let err_reg = node
        .register_cell("CELL-SITE(new)", escalate_ns + 2)
        .expect_err("new writer must refuse in degraded mode");
    assert_eq!(err_reg.exit_code(), 4);

    let err_xfer = node
        .transfer_lease("CELL-SITE(lumwana)", "node-b", escalate_ns + 3)
        .expect_err("lease transfer must refuse in degraded mode");
    assert_eq!(err_xfer.exit_code(), 4);

    // Status remains readable and reports read_only_degraded + failed cell.
    let status = node.status_json();
    assert!(
        status.contains("\"mode\":\"read_only_degraded\""),
        "{status}"
    );
    assert!(
        status.contains("\"read_only_cell\":\"CELL-SITE(lumwana)\""),
        "{status}"
    );

    // 2. PeerSession escalation marks ONLY that peer stale; other peers & local authority run on!
    let mut cfg2 = NodeConfig::new("site-kibali", Role::Site, guard.0.join("kibali")).expect("cfg");
    cfg2.cells = vec!["CELL-SITE(kibali)".to_string()];
    cfg2.peers = vec!["peer-bad".to_string(), "peer-good".to_string()];
    let mut node2 = FminedNode::boot(cfg2, 1_000).expect("boot2");
    node2
        .start_transfer("root-abc", "peer-bad", 2_000)
        .expect("start transfer");

    let bad_peer = Child::keyed(RegionKind::PeerSession, "peer-bad");
    for i in 0..RESTARTS {
        let out = node2
            .report_failure(&bad_peer, 10_000 + (i as u64) * 1_000)
            .expect("peer restart");
        assert!(matches!(out, Outcome::Restart { .. }));
    }
    let stale_out = node2
        .report_failure(&bad_peer, 20_000)
        .expect("peer stale escalation");
    assert!(matches!(
        &stale_out,
        Outcome::PeerStale { peer, stopped } if peer == "peer-bad" && stopped.len() == 2
    ));
    assert_eq!(node2.mode(), &NodeMode::Running);
    assert!(node2.supervisor().is_stale("peer-bad"));
    assert!(!node2.supervisor().is_stale("peer-good"));
    // Local cell writes still succeed cleanly while peer-bad is stale!
    let receipt = node2
        .commit_put("CELL-SITE(kibali)", "prod/shift1", b"ok".to_vec(), 25_000)
        .expect("local authority must remain writable when peer is stale");
    assert_eq!(receipt.seq, 0);
    assert!(
        node2
            .status_json()
            .contains("\"stale_peers\":[\"peer-bad\"]")
    );
}

#[test]
fn test_leases_fencing_epochs_and_po_bed_1_oracle() {
    let guard = temp_node_dir("leases");
    let cell = "CELL-SITE(carlin)";
    let mut cfg = NodeConfig::new("node-primary", Role::Site, guard.0.join("carlin")).expect("cfg");
    cfg.cells = vec![cell.to_string()];
    let mut node = FminedNode::boot(cfg, 1_000).expect("boot");

    let lease1 = node.active_leases()[cell].clone();
    assert_eq!(lease1.epoch, 1);

    let mut events = vec![LeaseEvent::GrantLease {
        cell_id: cell.to_string(),
        epoch: lease1.epoch,
        holder_id: lease1.holder_id.clone(),
    }];

    // Epoch 1 commit succeeds.
    let r0 = node
        .commit_put(cell, "assay/001", b"au=3.2".to_vec(), 2_000)
        .expect("epoch 1 commit");
    assert_eq!((r0.epoch, r0.seq), (1, 0));
    events.push(LeaseEvent::ApplyBatch {
        cell_id: cell.to_string(),
        epoch: lease1.epoch,
        holder_id: lease1.holder_id.clone(),
        quarantined: false,
    });

    // Transfer lease -> epoch monotonically advances to 2.
    let lease2 = node
        .transfer_lease(cell, "node-standby", 3_000)
        .expect("transfer lease");
    assert_eq!(lease2.epoch, 2);
    events.push(LeaseEvent::GrantLease {
        cell_id: cell.to_string(),
        epoch: lease2.epoch,
        holder_id: lease2.holder_id.clone(),
    });

    // Stale epoch-1 commit attempt with old lease1 is refused (FMINE-REF-502)!
    let prev = node.ledger().head_hash(cell).expect("head");
    let stale_batch = DeltaBatch {
        format_version: FMT_LEDGER_V2,
        cell_id: cell.to_string(),
        epoch: lease1.epoch,
        seq: 1,
        prev_hash: prev,
        anchor: LedgerAnchor {
            format_version: FMT_ANCHOR_V1,
            cell_id: cell.to_string(),
            ledger_epoch: lease1.epoch,
            commit_sequence: 1,
            adapter_registry_epoch: 1,
            schema_epoch: 1,
            policy_epoch: 1,
            privacy_epoch: 1,
            residency_epoch: 1,
            state_root: sha256(b"stale"),
        },
        deltas: vec![DeltaOp::new("assay/stale", DeltaKind::Put, b"bad".to_vec())],
        witnesses: Vec::new(),
        cross_cell_refs: Vec::new(),
    };
    let fenced_err = node
        .commit_batch(&lease1, stale_batch.clone(), 4_000)
        .expect_err("stale lease commit must be fenced");
    assert_eq!(fenced_err.to_refusal().code, "FMINE-REF-502");
    assert_eq!(node.ledger().committed_count(cell).expect("cnt"), 1);

    // Split-brain replica arrival from epoch 1 is quarantined without mutating head (F6).
    let admit = node
        .admit_replica(stale_batch, 5_000)
        .expect("admit replica");
    assert!(matches!(admit, AdmitOutcome::Quarantined { .. }));
    assert_eq!(node.ledger().committed_count(cell).expect("cnt"), 1);
    events.push(LeaseEvent::ApplyBatch {
        cell_id: cell.to_string(),
        epoch: lease1.epoch,
        holder_id: lease1.holder_id.clone(),
        quarantined: true,
    });

    // The previous node cannot use its implicit local writer path after transfer.
    let refused = node
        .commit_put(cell, "assay/002", b"au=4.1".to_vec(), 6_000)
        .expect_err("implicit write after transfer");
    assert_eq!(refused.to_refusal().code, "FMINE-REF-502");
    // The explicit epoch 2 grant can commit.
    let batch = next_batch(
        &node,
        cell,
        vec![DeltaOp::new(
            "assay/002",
            DeltaKind::Put,
            b"au=4.1".to_vec(),
        )],
    );
    let r1 = node
        .commit_batch(&lease2, batch, 6_000)
        .expect("epoch 2 commit");
    assert_eq!((r1.epoch, r1.seq), (2, 1));
    events.push(LeaseEvent::ApplyBatch {
        cell_id: cell.to_string(),
        epoch: lease2.epoch,
        holder_id: lease2.holder_id.clone(),
        quarantined: false,
    });

    // PO-BED-1 oracle verifies zero fencing violations across the full lease lifecycle!
    assert!(check_po_bed_1_single_writer(&events).is_empty());
}

#[cfg(unix)]
#[test]
fn test_unix_socket_ipc_persists_verified_fmt_seg_1_and_enforces_degraded_exit_4() {
    use fmine_service::socket::{FminedClient, FminedServer};

    let guard = temp_node_dir("ipc");
    let socket_guard = temp_socket_dir("ipc");
    let cell = "CELL-SITE(pueblo_viejo)";
    let mut cfg = NodeConfig::new("site-pv", Role::Site, &guard.0).expect("cfg");
    cfg.socket_path = socket_guard.0.join("fmined.sock");
    cfg.cells = vec![cell.to_string()];
    cfg.persist_segments = true;

    let node = FminedNode::boot(cfg, 1_000).expect("boot");
    let seg_path = node.segment_path(cell).expect("segment path").to_path_buf();
    let sock_path = node.config().socket_path.clone();

    let shared = Arc::new(Mutex::new(node));
    let server = FminedServer::bind(Arc::clone(&shared)).expect("bind socket");

    // A second daemon trying to bind the same live socket MUST be refused with SocketInUse!
    let dup_err = FminedServer::bind(Arc::clone(&shared))
        .err()
        .expect("duplicate bind on live socket must refuse");
    assert!(matches!(dup_err, ServiceError::SocketInUse { .. }));

    let handle = thread::spawn(move || server.serve_until_shutdown());

    // 1. Ping & status over Unix socket.
    let ping = FminedClient::send_request(&sock_path, "{\"op\":\"ping\"}").expect("ping");
    assert!(ping.contains("\"ok\":true"), "{ping}");
    assert!(ping.contains("\"node_id\":\"site-pv\""), "{ping}");

    let status = FminedClient::send_request(&sock_path, "{\"op\":\"status\"}").expect("status");
    assert!(
        status.contains("\"schema\":\"fmine.fmined.status.v1\""),
        "{status}"
    );
    assert!(
        status.contains("\"reserve_disclosure_claim\":false"),
        "{status}"
    );

    // 2. Commit two batches over socket; while fmined is actively writing, its SemanticSegmentWriter
    //    holds an exclusive OS lock on the FMT-SEG-1 file!
    let c0 = FminedClient::send_request(
        &sock_path,
        "{\"op\":\"commit\",\"cell_id\":\"CELL-SITE(pueblo_viejo)\",\"key\":\"lot/1\",\"value\":\"dry_t=1250\"}",
    )
    .expect("commit 0");
    assert!(c0.contains("\"ok\":true"), "{c0}");
    assert!(c0.contains("\"seq\":0"), "{c0}");

    let c1 = FminedClient::send_request(
        &sock_path,
        "{\"op\":\"commit\",\"cell_id\":\"CELL-SITE(pueblo_viejo)\",\"key\":\"lot/2\",\"value\":\"dry_t=1310\"}",
    )
    .expect("commit 1");
    assert!(c1.contains("\"ok\":true"), "{c1}");
    assert!(c1.contains("\"seq\":1"), "{c1}");

    assert!(
        verify_segment(&seg_path).is_err(),
        "live SemanticSegmentWriter must hold exclusive lock while node is writable"
    );

    let leases = FminedClient::send_request(&sock_path, "{\"op\":\"leases\"}").expect("leases");
    assert!(leases.contains("\"committed_count\":2"), "{leases}");

    // 3. Trigger writer escalation -> fmined drops segment writers (releasing the lock so
    //    `fmine doctor` / `verify_segment` can inspect the hash chain per §26.7!), refuses socket
    //    writes with exit_code: 4, and keeps serving read-only status!
    {
        let mut locked = shared.lock().expect("lock");
        let writer = Child::keyed(RegionKind::LedgerWriter, cell);
        for i in 0..=RESTARTS {
            let _ = locked
                .report_failure(&writer, 50_000 + (i as u64) * 1_000)
                .expect("fail");
        }
    }
    let verified = verify_segment(&seg_path)
        .expect("segment lock must be released on ReadOnly so doctor can verify hash chain");
    assert_eq!(verified.cell_id, cell);
    assert_eq!(verified.record_count, 2);
    assert_eq!(verified.torn_bytes, 0);

    let blocked = FminedClient::send_request(
        &sock_path,
        "{\"op\":\"commit\",\"cell_id\":\"CELL-SITE(pueblo_viejo)\",\"key\":\"lot/3\",\"value\":\"blocked\"}",
    )
    .expect("blocked commit response");
    assert!(blocked.contains("\"ok\":false"), "{blocked}");
    assert!(blocked.contains("\"exit_code\":4"), "{blocked}");

    let degraded_status =
        FminedClient::send_request(&sock_path, "{\"op\":\"status\"}").expect("degraded status");
    assert!(
        degraded_status.contains("\"mode\":\"read_only_degraded\""),
        "{degraded_status}"
    );

    // 4. Malformed request refuses cleanly without crashing server.
    let bad = FminedClient::send_request(&sock_path, "not-json").expect("bad response");
    assert!(bad.contains("\"ok\":false"), "{bad}");
    assert!(bad.contains("\"code\":\"FMINE-REF-208\""), "{bad}");

    // 5. Shutdown stops server cleanly, refuses further writes, and removes socket file on Drop!
    let bye = FminedClient::send_request(&sock_path, "{\"op\":\"shutdown\"}").expect("shutdown");
    assert!(bye.contains("\"shutting_down\""), "{bye}");
    handle
        .join()
        .expect("server thread join")
        .expect("server exit ok");
    assert!(
        !sock_path.exists(),
        "fmined.sock must be removed cleanly on shutdown"
    );
    {
        let mut locked = shared.lock().expect("lock after shutdown");
        assert!(matches!(
            locked.register_cell("CELL-SITE(after_stop)", 99_000),
            Err(ServiceError::Stopped)
        ));
    }

    // 6. Server refuses to overwrite a regular non-socket file at socket_path.
    let regular_file = socket_guard.0.join("do_not_delete.txt");
    fs::write(&regular_file, b"keep-me").expect("write regular file");
    let mut cfg_reg = NodeConfig::new("site-guard", Role::Site, guard.0.join("g")).expect("cfg");
    cfg_reg.socket_path = regular_file.clone();
    let guard_node = Arc::new(Mutex::new(FminedNode::boot(cfg_reg, 1_000).expect("boot")));
    let err = FminedServer::bind(guard_node)
        .err()
        .expect("refuse non-socket path");
    assert!(
        matches!(err, ServiceError::Io { ref detail } if detail.contains("refusing to overwrite non-socket path")),
        "{err}"
    );
    assert_eq!(fs::read(&regular_file).expect("still intact"), b"keep-me");
}

#[cfg(unix)]
#[test]
fn test_unix_socket_refuses_an_overlong_address_before_creating_its_parent() {
    use fmine_service::socket::FminedServer;

    let guard = temp_node_dir("long-ipc");
    let socket_parent = guard.0.join("x".repeat(108));
    let mut cfg = NodeConfig::new("site-long", Role::Site, &guard.0).expect("cfg");
    cfg.socket_path = socket_parent.join("fmined.sock");
    let node = Arc::new(Mutex::new(FminedNode::boot(cfg, 1_000).expect("boot")));
    let err = FminedServer::bind(node).err().expect("refuse long path");
    assert!(
        matches!(err, ServiceError::Io { ref detail } if detail.contains("--socket")),
        "{err}"
    );
    assert!(
        !socket_parent.exists(),
        "invalid address created its parent"
    );
}

#[cfg(unix)]
#[test]
fn test_unix_socket_recovers_abandoned_stream_and_preserves_replacement_on_drop() {
    use std::os::unix::net::{UnixListener, UnixStream};

    use fmine_service::socket::FminedServer;

    let guard = temp_node_dir("socket-replace");
    let socket_guard = temp_socket_dir("ipc-replace");
    let path = socket_guard.0.join("fmined.sock");
    drop(UnixListener::bind(&path).expect("leave an abandoned stream socket"));
    let mut cfg = NodeConfig::new("site-recover", Role::Site, &guard.0).expect("cfg");
    cfg.socket_path = path.clone();
    let node = Arc::new(Mutex::new(FminedNode::boot(cfg, 1_000).expect("boot")));
    let server = FminedServer::bind(node).expect("recover the abandoned socket");
    UnixStream::connect(&path).expect("the recovered stream accepts connections");

    fs::rename(&path, socket_guard.0.join("old.sock")).expect("move old listener aside");
    let replacement = UnixListener::bind(&path).expect("bind a replacement listener");
    drop(server);

    let _client = UnixStream::connect(&path).expect("shutdown preserved the replacement listener");
    replacement
        .accept()
        .expect("replacement receives connection");
}

#[cfg(unix)]
#[test]
fn test_unix_socket_preserves_live_datagram_endpoint_on_probe_error() {
    use std::os::unix::net::UnixDatagram;

    use fmine_service::socket::FminedServer;

    let guard = temp_node_dir("socket-datagram");
    let socket_guard = temp_socket_dir("ipc-dgram");
    let path = socket_guard.0.join("fmined.sock");
    let datagram = UnixDatagram::bind(&path).expect("bind live datagram endpoint");
    let mut cfg = NodeConfig::new("site-dgram", Role::Site, &guard.0).expect("cfg");
    cfg.socket_path = path.clone();
    let node = Arc::new(Mutex::new(FminedNode::boot(cfg, 1_000).expect("boot")));
    let error = FminedServer::bind(node)
        .err()
        .expect("refuse other endpoint");
    assert!(
        matches!(error, ServiceError::Io { ref detail } if detail.contains("failed to probe socket")),
        "{error}"
    );
    UnixDatagram::unbound()
        .expect("open datagram sender")
        .send_to(b"live", &path)
        .expect("datagram path survived the stream probe");
    datagram.set_nonblocking(true).expect("nonblocking receive");
    let mut message = [0; 4];
    assert_eq!(datagram.recv(&mut message).expect("receive datagram"), 4);
    assert_eq!(&message, b"live");
}

#[test]
fn test_fmined_binary_once_status_across_roles() {
    let guard = temp_node_dir("bin");
    let bin = env!("CARGO_BIN_EXE_fmined");

    let out_site = Command::new(bin)
        .args([
            "--role",
            "site",
            "--node-id",
            "site-reko-diq",
            "--data-dir",
            &guard.0.join("site").to_string_lossy(),
            "--cell",
            "CELL-SITE(reko_diq)",
            "--peer",
            "peer-enterprise",
            "--once-status",
        ])
        .output()
        .expect("run fmined site");
    assert!(
        out_site.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out_site.stderr)
    );
    let stdout = String::from_utf8(out_site.stdout).expect("utf8");
    assert!(stdout.contains("\"role\":\"site\""), "{stdout}");
    assert!(stdout.contains("CELL-SITE(reko_diq)"), "{stdout}");
    assert!(stdout.contains("\"Ingest\""), "{stdout}");
    assert!(!stdout.contains("\"FinanceBridge\""), "{stdout}");

    let out_ent = Command::new(bin)
        .args([
            "--role",
            "enterprise",
            "--node-id",
            "ent-toronto",
            "--data-dir",
            &guard.0.join("ent").to_string_lossy(),
            "--once-status",
        ])
        .output()
        .expect("run fmined ent");
    assert!(out_ent.status.success());
    let stdout_ent = String::from_utf8(out_ent.stdout).expect("utf8");
    assert!(
        stdout_ent.contains("\"role\":\"enterprise\""),
        "{stdout_ent}"
    );
    assert!(stdout_ent.contains("\"FinanceBridge\""), "{stdout_ent}");
    assert!(!stdout_ent.contains("\"Ingest\""), "{stdout_ent}");

    // Unknown role exits 2 (usage error).
    let out_bad = Command::new(bin)
        .args([
            "--role",
            "invalid-role",
            "--node-id",
            "x",
            "--data-dir",
            &guard.0.to_string_lossy(),
            "--once-status",
        ])
        .output()
        .expect("run fmined invalid");
    assert_eq!(out_bad.status.code(), Some(2));
}

fn persistent_config(dir: &std::path::Path, cell: &str) -> NodeConfig {
    let mut config = NodeConfig::new("site-primary", Role::Site, dir).unwrap();
    config.cells.push(cell.to_string());
    config.persist_segments = true;
    config
}

fn next_batch(node: &FminedNode, cell: &str, mut deltas: Vec<DeltaOp>) -> DeltaBatch {
    let epoch = node.active_leases()[cell].epoch;
    let seq = node.ledger().committed_count(cell).unwrap();
    deltas.sort();
    DeltaBatch {
        format_version: FMT_LEDGER_V2,
        cell_id: cell.to_string(),
        epoch,
        seq,
        prev_hash: node.ledger().head_hash(cell).unwrap(),
        anchor: LedgerAnchor {
            format_version: FMT_ANCHOR_V1,
            cell_id: cell.to_string(),
            ledger_epoch: epoch,
            commit_sequence: seq,
            adapter_registry_epoch: 1,
            schema_epoch: 1,
            policy_epoch: 9,
            privacy_epoch: 1,
            residency_epoch: 11,
            state_root: sha256(b"synthetic evidence"),
        },
        deltas,
        witnesses: Vec::new(),
        cross_cell_refs: Vec::new(),
    }
}

#[test]
fn test_durable_restart_keeps_prefix_and_resumes_witnessed_commits() {
    let dir = temp_node_dir("recover-prefix");
    let cell = "CELL-EVID(recovery)";
    let config = persistent_config(&dir.0, cell);
    let mut node = FminedNode::boot(config.clone(), 1).unwrap();
    let path = node.segment_path(cell).unwrap().to_path_buf();
    let first = next_batch(
        &node,
        cell,
        vec![
            DeltaOp::new("assay/a", DeltaKind::Put, vec![1]),
            DeltaOp::new("lab/a", DeltaKind::ReserveObligation, Vec::new()),
        ],
    );
    assert!(matches!(
        node.admit_replica(first, 2).unwrap(),
        AdmitOutcome::Committed { .. }
    ));
    let prefix = node.ledger().as_of_seq(cell, 1).unwrap();
    let witness = node.ledger().key_witness(cell, "assay/a").unwrap();
    let old_lease = node.active_leases()[cell].clone();
    assert!(
        FminedNode::boot(config.clone(), 3).is_err(),
        "one writer per file"
    );
    let bytes = fs::read(&path).unwrap();
    node.shutdown();

    let mut recovered = FminedNode::boot(config.clone(), 4).unwrap();
    let lease = recovered.active_leases()[cell].clone();
    assert_eq!((lease.epoch, lease.acquired_seq), (3, 2));
    assert_eq!(recovered.ledger().as_of_seq(cell, 1).unwrap(), prefix);
    assert!(fs::read(&path).unwrap().starts_with(&bytes));
    let grant = &recovered.ledger().batches(cell).unwrap()[2];
    assert_eq!(
        (grant.anchor.policy_epoch, grant.anchor.residency_epoch),
        (9, 11)
    );
    assert_eq!(
        fmine_ledger::cell::CellLease::from_bytes(&grant.deltas[0].payload).unwrap(),
        lease
    );

    let mut correction = next_batch(
        &recovered,
        cell,
        vec![
            DeltaOp::new("assay/a", DeltaKind::Supersede, vec![2]),
            DeltaOp::new("lab/a", DeltaKind::ResolveObligation, Vec::new()),
        ],
    );
    correction.witnesses.push(witness);
    let before = fs::read(&path).unwrap();
    let mut wrong_head = lease.clone();
    wrong_head.prior_head = old_lease.prior_head;
    for stale in [&old_lease, &wrong_head] {
        let refused = recovered
            .commit_batch(stale, correction.clone(), 5)
            .unwrap_err();
        assert_eq!(refused.to_refusal().code, "FMINE-REF-502");
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    let mut wrong_epoch = correction.clone();
    wrong_epoch.epoch += 1;
    wrong_epoch.anchor.ledger_epoch += 1;
    assert_eq!(
        recovered
            .commit_batch(&lease, wrong_epoch, 6)
            .unwrap_err()
            .to_refusal()
            .code,
        "FMINE-REF-502"
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    // DESIGN. One batch cannot durably record two different owners of the same grant.
    let mut ambiguous = next_batch(&recovered, cell, Vec::new());
    let mut record = lease.clone();
    record.acquired_seq = ambiguous.seq;
    record.prior_head = ambiguous.prev_hash;
    for holder in [lease.holder_id.as_str(), "site-standby"] {
        record.holder_id = holder.to_owned();
        ambiguous.deltas.push(DeltaOp::new(
            "fmined/lease",
            DeltaKind::TransferLease,
            record.to_bytes().unwrap(),
        ));
    }
    ambiguous.deltas.sort();
    assert_eq!(
        recovered
            .admit_replica(ambiguous, 7)
            .unwrap_err()
            .to_refusal()
            .code,
        "FMINE-REF-505"
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    let mut stale_replica = correction.clone();
    stale_replica.epoch = old_lease.epoch;
    stale_replica.anchor.ledger_epoch = old_lease.epoch;
    assert!(matches!(
        recovered.admit_replica(stale_replica, 7).unwrap(),
        AdmitOutcome::Quarantined(_)
    ));
    assert_eq!(fs::read(&path).unwrap(), before);
    let committed = recovered.commit_batch(&lease, correction, 8).unwrap();
    assert_eq!((committed.epoch, committed.seq), (3, 3));
    let repaired_prefix = recovered.ledger().as_of_seq(cell, 4).unwrap();
    recovered.shutdown();
    assert_eq!(verify_segment(&path).unwrap().record_count, 4);

    let again = FminedNode::boot(config, 9).unwrap();
    assert_eq!(again.ledger().as_of_seq(cell, 4).unwrap(), repaired_prefix);
    assert_eq!(
        again.ledger().key_history(cell, "assay/a").unwrap().len(),
        2
    );
    assert!(again.ledger().open_obligations(cell).unwrap().is_empty());
}

#[test]
fn test_durable_restart_fences_legacy_leases_and_retains_idle_transfer() {
    use fmine_ledger::l0::L0Ledger;

    let dir = temp_node_dir("recover-lease");
    let cell = "CELL-EVID(legacy)";
    let config = persistent_config(&dir.0, cell);
    let mut node = FminedNode::boot(config.clone(), 1).unwrap();
    let path = node.segment_path(cell).unwrap().to_path_buf();
    node.shutdown();
    let mut legacy = L0Ledger::new();
    legacy.create_cell(cell, &config.node_id).unwrap();
    legacy.transfer_lease(cell, &config.node_id).unwrap();
    let lost = legacy.transfer_lease(cell, &config.node_id).unwrap();

    let mut recovered = FminedNode::boot(config.clone(), 2).unwrap();
    let lease = &recovered.active_leases()[cell];
    assert_eq!(lease.epoch, lost.epoch);
    assert!(lease.acquired_seq > lost.acquired_seq);
    let batch = next_batch(
        &recovered,
        cell,
        vec![DeltaOp::new("blocked", DeltaKind::Put, vec![1])],
    );
    assert_eq!(
        recovered
            .commit_batch(&lost, batch, 3)
            .unwrap_err()
            .to_refusal()
            .code,
        "FMINE-REF-502"
    );
    let grant = recovered.transfer_lease(cell, "site-standby", 4).unwrap();
    let before = fs::read(&path).unwrap();
    assert_eq!(
        recovered
            .commit_put(cell, "blocked", vec![1], 5)
            .unwrap_err()
            .to_refusal()
            .code,
        "FMINE-REF-502"
    );
    recovered.shutdown();
    assert_eq!(verify_segment(&path).unwrap().record_count, 3);
    assert_eq!(
        FminedNode::boot(config.clone(), 6)
            .err()
            .expect("old holder must refuse on boot")
            .to_refusal()
            .code,
        "FMINE-REF-502"
    );
    assert_eq!(fs::read(&path).unwrap(), before);

    let mut standby = config;
    standby.node_id = grant.holder_id;
    let mut acquired = FminedNode::boot(standby, 7).unwrap();
    let append = acquired.commit_put(cell, "continued", vec![2], 8).unwrap();
    assert_eq!((append.epoch, append.seq), (grant.epoch + 2, 5));
}

#[test]
fn test_fmined_binary_reopens_verified_segment_and_refuses_torn_tail() {
    use std::io::Write as _;

    let dir = temp_node_dir("recover-bin");
    let cell = "CELL-EVID(binary-restart)";
    let config = persistent_config(&dir.0, cell);
    let mut node = FminedNode::boot(config.clone(), 1).unwrap();
    node.commit_put(cell, "original", vec![1], 2).unwrap();
    let path = node.segment_path(cell).unwrap().to_path_buf();
    node.shutdown();
    let prior = fs::read(&path).unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_fmined"))
            .args(["--role", "site", "--node-id", &config.node_id, "--data-dir"])
            .arg(&dir.0)
            .args(["--cell", cell, "--once-status"])
            .output()
            .unwrap()
    };
    let out = run();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let status = String::from_utf8(out.stdout).unwrap();
    assert!(status.contains(cell), "{status}");
    assert_eq!(verify_segment(&path).unwrap().record_count, 3);
    assert!(fs::read(&path).unwrap().starts_with(&prior));

    fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(&[0x00])
        .unwrap();
    let before = fs::read(&path).unwrap();
    let out = run();
    assert!(!out.status.success(), "torn tail must refuse boot");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("torn"),
        "{:?}",
        out.stderr
    );
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn test_version_vector_sync_lag_and_site_telemetry_backpressure_over_ipc() {
    use fmine_sync::version_vector::{CellLagStatus, VersionVector};
    use fmine_telemetry::backpressure::IngestPolicy;
    use fmine_telemetry::segment::TelemetrySample;

    let dir = temp_node_dir("sync_telemetry_ipc");
    #[cfg(unix)]
    let sock_dir = temp_socket_dir("sync_tel");
    let mut cfg = NodeConfig::new("site-sync-tel-01", Role::Site, &dir.0).unwrap();
    cfg.cells = vec!["CELL-SITE-A".to_string()];
    #[cfg(unix)]
    {
        cfg.socket_path = sock_dir.0.join("fmined.sock");
    }

    let mut site = FminedNode::boot(cfg, 1_000).unwrap();
    site.commit_put("CELL-SITE-A", "k1", b"v1".to_vec(), 2_000)
        .unwrap();

    // 1. Canonical VersionVector wire round-trip and lag/staleness detection.
    let vv1 = site.version_vector(10_000);
    let wire = vv1.to_bytes();
    assert_eq!(VersionVector::from_bytes(&wire).unwrap(), vv1);

    let mut peer_cfg = NodeConfig::new("ent-sync-01", Role::Enterprise, dir.0.join("ent")).unwrap();
    peer_cfg.cells = vec!["CELL-SITE-A".to_string()];
    let mut ent = FminedNode::boot(peer_cfg, 1_000).unwrap();

    // Enterprise cannot enable Site telemetry ingest (§26.6 role isolation).
    let policy = IngestPolicy {
        site_id: "SITE-A".to_string(),
        seal_interval_ns: 60_000_000_000,
        max_segment_samples: 100,
        max_segment_bytes: 16_384,
        max_batch_admit_samples: 4,
        downsample_stride: 2,
        ring_capacity_samples: 16,
    };
    assert!(ent.enable_telemetry_ingest(policy.clone()).is_err());

    // Lag report sees enterprise behind site (committed_count 0 vs 1).
    let lag = ent.sync_lag_report(&vv1, 10_500, 5_000);
    assert!(matches!(
        lag.per_cell.get("CELL-SITE-A"),
        Some(CellLagStatus::Behind {
            local_seq: 0,
            remote_seq: 1,
            missing_batches: 1
        })
    ));

    // 2. Site telemetry ingest: normal batch + overload backpressure with ContinuityReceipt.
    site.enable_telemetry_ingest(policy).unwrap();
    let normal: Vec<TelemetrySample> = (0..3)
        .map(|i| TelemetrySample {
            signal_id: 1,
            timestamp_ns: 1_000 + i * 100,
            value_scaled: 100 + i as i64,
            scale_exp10: -2,
            quality_flags: 0,
        })
        .collect();
    let out1 = site.ingest_telemetry_batch(&normal).unwrap();
    assert_eq!(out1.admitted_count, 3);
    assert_eq!(out1.dropped_count, 0);
    assert!(out1.continuity_receipt.is_none());

    let overload: Vec<TelemetrySample> = (0..8)
        .map(|i| TelemetrySample {
            signal_id: 1,
            timestamp_ns: 2_000 + i * 100,
            value_scaled: 200 + i as i64,
            scale_exp10: -2,
            quality_flags: 0,
        })
        .collect();
    let out2 = site.ingest_telemetry_batch(&overload).unwrap();
    assert_eq!(out2.admitted_count + out2.dropped_count, 8);
    assert!(out2.dropped_count > 0);
    assert!(out2.continuity_receipt.is_some());
    assert_eq!(site.telemetry_receipts().len(), 1);

    let status_before = site.status_json();
    assert!(
        status_before.contains("\"version_vector_sha256\":\""),
        "{status_before}"
    );
    assert!(
        status_before.contains("\"total_offered\":11"),
        "{status_before}"
    );
    assert!(
        status_before.contains("\"continuity_receipts\":1"),
        "{status_before}"
    );

    // 3. Live Unix domain socket exposes version_vector and telemetry_status.
    #[cfg(unix)]
    {
        use fmine_service::socket::{FminedClient, FminedServer};
        let sock_path = site.config().socket_path.clone();
        let shared = Arc::new(Mutex::new(site));
        let server = FminedServer::bind(Arc::clone(&shared)).unwrap();
        let handle = thread::spawn(move || server.serve_until_shutdown());

        let vv_reply =
            FminedClient::send_request(&sock_path, "{\"op\":\"version_vector\"}").unwrap();
        assert!(vv_reply.contains("\"ok\":true"), "{vv_reply}");
        assert!(vv_reply.contains("\"vver_sha256\":\""), "{vv_reply}");
        assert!(vv_reply.contains("\"CELL-SITE-A\""), "{vv_reply}");

        let tel_reply =
            FminedClient::send_request(&sock_path, "{\"op\":\"telemetry_status\"}").unwrap();
        assert!(tel_reply.contains("\"ok\":true"), "{tel_reply}");
        assert!(tel_reply.contains("\"enabled\":true"), "{tel_reply}");
        assert!(tel_reply.contains("\"total_offered\":11"), "{tel_reply}");

        // DESIGN. Exercise read-only escalation while the node is still serving.
        let writer = Child::keyed(RegionKind::LedgerWriter, "CELL-SITE-A");
        let denied = {
            let mut node = shared.lock().unwrap();
            for i in 0..=RESTARTS {
                node.report_failure(&writer, 100_000 + (i as u64 + 1) * 1_000)
                    .unwrap();
            }
            node.ingest_telemetry_batch(&normal).unwrap_err()
        };
        let _ = FminedClient::send_request(&sock_path, "{\"op\":\"shutdown\"}").unwrap();
        handle.join().unwrap().unwrap();
        assert!(matches!(denied, ServiceError::ReadOnlyDegraded { .. }));
        assert_eq!(denied.exit_code(), 4);

        let mut node = shared.lock().unwrap();
        assert!(matches!(
            node.report_failure(&writer, 200_000),
            Err(ServiceError::Stopped)
        ));
        assert_eq!(node.mode(), &NodeMode::Stopped);
    }
}

#[test]
fn version_vectors_keep_ledger_epochs_when_local_writers_lose_authority() {
    use fmine_sync::version_vector::CellLagStatus;

    let dir = temp_node_dir("sync_fence");
    let replicated = "CELL-REPLICA";
    let idle = "CELL-IDLE";
    let boot = |name: &str| {
        let mut config = NodeConfig::new(name, Role::Site, dir.0.join(name)).unwrap();
        config.cells = vec![replicated.into(), idle.into()];
        config.persist_segments = false;
        FminedNode::boot(config, 1_000).unwrap()
    };
    let mut local = boot("local");
    let mut peer = boot("peer");
    local
        .commit_put(replicated, "first", b"shared".to_vec(), 2_000)
        .unwrap();
    let committed = |node: &FminedNode| {
        node.ledger()
            .batches(replicated)
            .unwrap()
            .last()
            .unwrap()
            .clone()
    };
    peer.admit_replica(committed(&local), 2_000).unwrap();

    let new_lease = peer.transfer_lease(replicated, "peer", 3_000).unwrap();
    let before_append = peer.version_vector(3_000);
    assert_eq!(before_append.cells[replicated].epoch, new_lease.epoch);
    assert_eq!(before_append.cells[replicated].commit_seq, 1);

    peer.commit_put(replicated, "second", b"new era".to_vec(), 4_000)
        .unwrap();
    local.admit_replica(committed(&peer), 4_000).unwrap();
    assert!(!local.active_leases().contains_key(replicated));
    let replicated_vector = local.version_vector(5_000);
    assert_eq!(replicated_vector, peer.version_vector(5_000));
    let lag = peer.sync_lag_report(&replicated_vector, 6_000, 1_000);
    assert_eq!(lag.per_cell[replicated], CellLagStatus::InSync);
    let lag = peer.sync_lag_report(&replicated_vector, 6_001, 1_000);
    assert_eq!(
        lag.per_cell[replicated],
        CellLagStatus::Stale { age_ns: 1_001 }
    );

    let idle_lease = local.transfer_lease(idle, "local", 6_000).unwrap();
    let before_degrade = local.version_vector(7_000);
    assert_eq!(before_degrade.cells[idle].epoch, idle_lease.epoch);
    assert_eq!(before_degrade.cells[idle].commit_seq, 0);
    let writer = Child::keyed(RegionKind::LedgerWriter, idle);
    for i in 0..=RESTARTS {
        local.report_failure(&writer, 7_000 + i as u64).unwrap();
    }
    assert!(matches!(local.mode(), NodeMode::ReadOnlyDegraded { .. }));
    assert!(local.active_leases().is_empty());
    assert_eq!(local.version_vector(7_000), before_degrade);

    local.shutdown();
    assert_eq!(local.mode(), &NodeMode::Stopped);
    assert_eq!(local.version_vector(7_000), before_degrade);
}

#[test]
fn telemetry_enable_retry_keeps_pending_samples_and_receipts() {
    use fmine_telemetry::backpressure::IngestPolicy;
    use fmine_telemetry::segment::TelemetrySample;

    let dir = temp_node_dir("telemetry_retry");
    let config = NodeConfig::new("telemetry-retry", Role::Site, &dir.0).unwrap();
    let mut node = FminedNode::boot(config, 1_000).unwrap();
    let policy = IngestPolicy {
        site_id: "SITE-RETRY".into(),
        seal_interval_ns: 60_000_000_000,
        max_segment_samples: 100,
        max_segment_bytes: 16_384,
        max_batch_admit_samples: 4,
        downsample_stride: 2,
        ring_capacity_samples: 16,
    };
    let batch = |start_ns: u64| {
        (0..8)
            .map(|offset| TelemetrySample {
                signal_id: 1,
                timestamp_ns: start_ns + offset,
                value_scaled: 100,
                scale_exp10: -2,
                quality_flags: 0,
            })
            .collect::<Vec<_>>()
    };
    node.enable_telemetry_ingest(policy.clone()).unwrap();
    let first = node.ingest_telemetry_batch(&batch(1_000)).unwrap();
    let first_receipt = first.continuity_receipt.unwrap();
    assert_eq!((first.admitted_count, first.dropped_count), (4, 4));
    assert!(first.sealed_segments.is_empty());
    let before_retry = node.telemetry_status_json();

    node.enable_telemetry_ingest(policy.clone()).unwrap();
    assert_eq!(node.telemetry_status_json(), before_retry);
    let mut changed = policy;
    changed.downsample_stride = 3;
    assert!(matches!(
        node.enable_telemetry_ingest(changed),
        Err(ServiceError::InvalidConfig { .. })
    ));
    assert_eq!(node.telemetry_status_json(), before_retry);
    assert_eq!(
        node.telemetry_receipts(),
        std::slice::from_ref(&first_receipt)
    );

    let second = node.ingest_telemetry_batch(&batch(2_000)).unwrap();
    assert_eq!(second.sealed_segments.len(), 1);
    let sealed = second.sealed_segments.first().unwrap();
    assert_eq!(
        (sealed.first_ts_ns, sealed.last_ts_ns, sealed.sample_count),
        (1_000, 1_006, 4)
    );
    sealed.verify_root().unwrap();
    let second_receipt = second.continuity_receipt.unwrap();
    assert_eq!(second_receipt.receipt_seq, first_receipt.receipt_seq + 1);
    assert_eq!(
        second_receipt.early_sealed_segment_root,
        sealed.segment_root
    );
    assert_eq!(node.telemetry_receipts(), &[first_receipt, second_receipt]);
    assert!(
        node.telemetry_status_json()
            .contains("\"total_offered\":16")
    );
}

#[test]
fn test_fmined_binary_telemetry_site_cli_wiring_and_role_isolation() {
    let dir = temp_node_dir("bin_telemetry_cli");
    let bin = env!("CARGO_BIN_EXE_fmined");

    // 1. Site role with --telemetry-site boots with live BoundedIngestEdge enabled.
    let ok = Command::new(bin)
        .args([
            "--role",
            "site",
            "--node-id",
            "site-carlin-tel",
            "--data-dir",
            &dir.0.to_string_lossy(),
            "--in-memory",
            "--telemetry-site",
            "carlin-mill",
            "--telemetry-max-batch",
            "8",
            "--telemetry-ring-capacity",
            "32",
            "--telemetry-stride",
            "2",
            "--once-status",
        ])
        .output()
        .expect("run fmined --telemetry-site");
    assert!(
        ok.status.success(),
        "fmined site telemetry failed: {}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let stdout = String::from_utf8(ok.stdout).expect("utf8");
    assert!(stdout.contains("\"enabled\":true"), "{stdout}");
    assert!(stdout.contains("\"site_id\":\"carlin-mill\""), "{stdout}");
    assert!(stdout.contains("\"capacity_samples\":8"), "{stdout}");
    assert!(stdout.contains("\"last_batch_offered\":0"), "{stdout}");
    assert!(stdout.contains("\"total_batches\":0"), "{stdout}");
    assert!(stdout.contains("\"raw_ring_capacity\":32"), "{stdout}");

    // 2. Non-site role refuses --telemetry-site (§26.6 role isolation, exit 2).
    let bad_role = Command::new(bin)
        .args([
            "--role",
            "enterprise",
            "--node-id",
            "ent-1",
            "--data-dir",
            &dir.0.to_string_lossy(),
            "--in-memory",
            "--telemetry-site",
            "carlin-mill",
            "--once-status",
        ])
        .output()
        .expect("run fmined enterprise telemetry");
    assert_eq!(bad_role.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&bad_role.stderr).contains("requires role 'site'"),
        "{}",
        String::from_utf8_lossy(&bad_role.stderr)
    );

    // 3. Orphan telemetry tuning flag without --telemetry-site refuses (exit 2).
    let orphan = Command::new(bin)
        .args([
            "--role",
            "site",
            "--node-id",
            "site-orphan",
            "--data-dir",
            &dir.0.to_string_lossy(),
            "--in-memory",
            "--telemetry-max-batch",
            "8",
            "--once-status",
        ])
        .output()
        .expect("run fmined orphan telemetry flag");
    assert_eq!(orphan.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&orphan.stderr).contains("require --telemetry-site"),
        "{}",
        String::from_utf8_lossy(&orphan.stderr)
    );
}

#[cfg(unix)]
#[test]
fn test_unix_socket_ipc_ingest_telemetry_obligations_and_duplicate_key_refusal() {
    use fmine_service::socket::{FminedClient, FminedServer};
    use fmine_telemetry::backpressure::IngestPolicy;

    let data_dir = temp_node_dir("ipc_tel_ob");
    let sock_dir = temp_socket_dir("ipc_tel_ob");
    let sock_path = sock_dir.0.join("fmined.sock");

    let mut cfg = NodeConfig::new("site-ipc-01", Role::Site, &data_dir.0).expect("cfg");
    cfg.cells = vec!["CELL-SITE-IPC".to_string()];
    cfg.persist_segments = true;
    cfg.socket_path = sock_path.clone();
    cfg.telemetry_policy = Some(IngestPolicy {
        site_id: "carlin-mill".to_string(),
        seal_interval_ns: 60_000_000_000,
        max_segment_samples: 100,
        max_segment_bytes: 16_384,
        max_batch_admit_samples: 4,
        downsample_stride: 2,
        ring_capacity_samples: 16,
    });

    let node = FminedNode::boot(cfg, 1_000).expect("boot");
    let shared = Arc::new(Mutex::new(node));
    let server = FminedServer::bind(Arc::clone(&shared)).expect("bind");
    let handle = thread::spawn(move || server.serve_until_shutdown().expect("serve"));

    // 1. Duplicate top-level JSON key (e.g. op shadowing) fails closed and never shuts down node.
    let dup = FminedClient::send_request(&sock_path, r#"{"op":"ping","op":"shutdown"}"#)
        .expect("dup key reply");
    assert!(dup.contains("\"ok\":false"), "{dup}");
    assert!(dup.contains("duplicate JSON field 'op'"), "{dup}");
    let ping = FminedClient::send_request(&sock_path, r#"{"op":"ping"}"#).expect("still alive");
    assert!(ping.contains("\"ok\":true"), "{ping}");

    // 2. Healthy ingest_telemetry batch over IPC updates counters with zero drops.
    let healthy_req = concat!(
        r#"{"op":"ingest_telemetry","samples":["#,
        r#"{"signal_id":7,"timestamp_ns":1000,"value_scaled":101,"scale_exp10":-2},"#,
        r#"{"signal_id":7,"timestamp_ns":1010,"value_scaled":102,"scale_exp10":-2,"quality_flags":0}"#,
        r#"]}"#
    );
    let healthy_rep = FminedClient::send_request(&sock_path, healthy_req).expect("healthy tel");
    assert!(healthy_rep.contains("\"ok\":true"), "{healthy_rep}");
    assert!(
        healthy_rep.contains("\"admitted_count\":2"),
        "{healthy_rep}"
    );
    assert!(healthy_rep.contains("\"dropped_count\":0"), "{healthy_rep}");
    assert!(
        healthy_rep.contains("\"continuity_receipt\":null"),
        "{healthy_rep}"
    );
    let tel1 = FminedClient::send_request(&sock_path, r#"{"op":"telemetry_status"}"#)
        .expect("telemetry_status 1");
    assert!(tel1.contains("\"last_batch_offered\":2"), "{tel1}");
    assert!(tel1.contains("\"total_batches\":1"), "{tel1}");
    assert!(tel1.contains("\"total_offered\":2"), "{tel1}");

    // 3. Overload ingest_telemetry batch (8 samples, cap=4) emits hashed ContinuityReceipt.
    let items: Vec<String> = (0..8u64)
        .map(|i| {
            format!(
                r#"{{"signal_id":7,"timestamp_ns":{},"value_scaled":{},"scale_exp10":-2}}"#,
                2_000 + i * 10,
                200 + i
            )
        })
        .collect();
    let overload_req = format!(
        r#"{{"op":"ingest_telemetry","samples":[{}]}}"#,
        items.join(",")
    );
    let overload_rep = FminedClient::send_request(&sock_path, &overload_req).expect("overload tel");
    assert!(overload_rep.contains("\"ok\":true"), "{overload_rep}");
    assert!(
        overload_rep.contains("\"admitted_count\":4")
            && overload_rep.contains("\"dropped_count\":4"),
        "{overload_rep}"
    );
    assert!(
        overload_rep.contains("\"drop_reason\":\"overload_downsampled\"")
            && overload_rep.contains("\"receipt_digest\":\""),
        "{overload_rep}"
    );

    // 4. Malformed ingest_telemetry payloads fail closed (non-array, unknown field, duplicate key).
    for bad in [
        r#"{"op":"ingest_telemetry","samples":"not-array"}"#,
        r#"{"op":"ingest_telemetry","samples":[{"signal_id":1,"timestamp_ns":10,"value_scaled":1,"scale_exp10":0,"bogus":1}]}"#,
        r#"{"op":"ingest_telemetry","samples":[{"signal_id":1,"signal_id":2,"timestamp_ns":10,"value_scaled":1,"scale_exp10":0}]}"#,
        r#"{"op":"ingest_telemetry","samples":[{"signal_id":1,"timestamp_ns":10,"value_scaled":1,"scale_exp10":0},]}"#,
    ] {
        let rep = FminedClient::send_request(&sock_path, bad).expect("bad tel reply");
        assert!(
            rep.contains("\"ok\":false"),
            "expected refusal for {bad}: {rep}"
        );
    }

    // 5. Live reserve_obligation & resolve_obligation over IPC update status.open_obligations.
    let blank_ob = FminedClient::send_request(
        &sock_path,
        r#"{"op":"reserve_obligation","cell_id":"CELL-SITE-IPC","obligation_id":"   "}"#,
    )
    .expect("blank ob reply");
    assert!(blank_ob.contains("\"ok\":false"), "{blank_ob}");

    let resv = FminedClient::send_request(
        &sock_path,
        r#"{"op":"reserve_obligation","cell_id":"CELL-SITE-IPC","obligation_id":"OB-TARP-IPC-1","payload":"wall crack"}"#,
    )
    .expect("reserve ob");
    assert!(resv.contains("\"ok\":true"), "{resv}");
    assert!(
        resv.contains("\"obligation_id\":\"OB-TARP-IPC-1\""),
        "{resv}"
    );

    let st_open = FminedClient::send_request(&sock_path, r#"{"op":"status"}"#).expect("status");
    assert!(
        st_open.contains("\"open_obligations_count\":1"),
        "{st_open}"
    );
    assert!(st_open.contains("OB-TARP-IPC-1"), "{st_open}");

    let dup_resv = FminedClient::send_request(
        &sock_path,
        r#"{"op":"reserve_obligation","cell_id":"CELL-SITE-IPC","obligation_id":"OB-TARP-IPC-1"}"#,
    )
    .expect("dup reserve");
    assert!(dup_resv.contains("\"ok\":false"), "{dup_resv}");

    let rslv = FminedClient::send_request(
        &sock_path,
        r#"{"op":"resolve_obligation","cell_id":"CELL-SITE-IPC","obligation_id":"OB-TARP-IPC-1","payload":"inspected"}"#,
    )
    .expect("resolve ob");
    assert!(rslv.contains("\"ok\":true"), "{rslv}");

    let st_clear = FminedClient::send_request(&sock_path, r#"{"op":"status"}"#).expect("status 2");
    assert!(
        st_clear.contains("\"open_obligations_count\":0")
            && st_clear.contains("\"open_obligations\":[]"),
        "{st_clear}"
    );

    let dup_rslv = FminedClient::send_request(
        &sock_path,
        r#"{"op":"resolve_obligation","cell_id":"CELL-SITE-IPC","obligation_id":"OB-TARP-IPC-1"}"#,
    )
    .expect("dup resolve");
    assert!(dup_rslv.contains("\"ok\":false"), "{dup_rslv}");

    // 6. ReadOnlyDegraded refuses ingest_telemetry, reserve_obligation, and resolve_obligation with exit 4.
    {
        let mut guard = shared.lock().expect("lock");
        let writer = Child::keyed(RegionKind::LedgerWriter, "CELL-SITE-IPC");
        for i in 0..=RESTARTS {
            let _ = guard.report_failure(&writer, 50_000 + (i as u64) * 1_000);
        }
    }
    for deg_req in [
        r#"{"op":"ingest_telemetry","samples":[{"signal_id":7,"timestamp_ns":9000,"value_scaled":1,"scale_exp10":0}]}"#,
        r#"{"op":"reserve_obligation","cell_id":"CELL-SITE-IPC","obligation_id":"OB-TARP-IPC-2"}"#,
        r#"{"op":"resolve_obligation","cell_id":"CELL-SITE-IPC","obligation_id":"OB-TARP-IPC-1"}"#,
    ] {
        let rep = FminedClient::send_request(&sock_path, deg_req).expect("degraded reply");
        assert!(
            rep.contains("\"ok\":false") && rep.contains("\"exit_code\":4"),
            "degraded mode must return exit_code 4 for {deg_req}: {rep}"
        );
    }

    let _ = FminedClient::send_request(&sock_path, r#"{"op":"shutdown"}"#);
    handle.join().expect("join server");
}

#[test]
fn test_nb20_1_metered_budget_rotating_obligations_persisted_degraded_and_clearance_gate() {
    use fmine_core::cert::{RecoveryClearance, VerifiedHeadBinding};
    use fmine_core::hash::blake3_hash;
    use fmine_runtime::budget::Budget;
    use fmine_runtime::obligations::{
        MIN_OBLIGATION_SEGMENT_BYTES, ObligationKind, RotatingObligationStore,
    };
    use fmine_service::node::READ_ONLY_AUDIT_MARKER_FILE;

    let guard = temp_node_dir("nb20-clearance");
    let data_dir = guard.0.join("site-node");
    let cell = "CELL-SITE(reko-diq)";

    let mut cfg = NodeConfig::new("site-rd-1", Role::Site, &data_dir).expect("cfg");
    cfg.cells = vec![cell.to_string()];
    cfg.persist_segments = true;
    cfg.obligation_max_segment_bytes = MIN_OBLIGATION_SEGMENT_BYTES;

    let mut node = FminedNode::boot(cfg.clone(), 1_000).expect("boot persistent site node");

    // 1. Metered commit succeeds within budget, then refuses BEFORE mutating authority once
    //    LedgerWriter's 250ms budget deadline expires (exit 6).
    let receipt = node
        .commit_put(cell, "k/initial", b"v0".to_vec(), 2_000)
        .expect("initial commit");
    let head_before = node.ledger().head_hash(cell).expect("head before");
    let seq_before = node.ledger().committed_count(cell).expect("seq before");
    assert_eq!(receipt.seq, 0);

    let lease = node.active_leases().get(cell).expect("lease").clone();
    let batch = DeltaBatch {
        format_version: FMT_LEDGER_V2,
        cell_id: cell.to_string(),
        epoch: lease.epoch,
        seq: seq_before,
        prev_hash: head_before,
        anchor: LedgerAnchor {
            format_version: FMT_ANCHOR_V1,
            cell_id: cell.to_string(),
            ledger_epoch: lease.epoch,
            commit_sequence: seq_before,
            adapter_registry_epoch: 1,
            schema_epoch: 1,
            policy_epoch: 1,
            privacy_epoch: 1,
            residency_epoch: 1,
            state_root: sha256(b"blocked-by-budget"),
        },
        deltas: vec![DeltaOp::new(
            "k/blocked-budget",
            DeltaKind::Put,
            b"must-not-commit".to_vec(),
        )],
        witnesses: Vec::new(),
        cross_cell_refs: Vec::new(),
    };
    let mut expired_meter =
        node.region_host()
            .meter_for(RegionKind::LedgerWriter, Budget::UNLIMITED, 5_000);
    let budget_err = node
        .commit_batch_metered(&lease, batch, &mut expired_meter, 5_000 + 250_000_000)
        .expect_err("expired ledger writer meter must refuse batch");
    assert_eq!(budget_err.exit_code(), 6);
    assert!(matches!(budget_err, ServiceError::BudgetExhausted { .. }));
    assert_eq!(
        node.ledger().head_hash(cell).expect("head unchanged"),
        head_before,
        "authority head digest MUST remain untouched after budget exhaustion"
    );
    assert_eq!(
        node.ledger().committed_count(cell).expect("seq unchanged"),
        seq_before
    );

    // 2. Drive rotating durable obligations across >= 3 WAL segments & verify PO-BED-5 region leak guard.
    node.open_seal_obligation("ob-seal-open", 10_000)
        .expect("open seal ob");
    let leak_err = node
        .close_region_scope("object_store", 10_500)
        .expect_err("closing object_store with open OB-SEAL must refuse");
    assert_eq!(leak_err.exit_code(), 6);
    assert!(matches!(leak_err, ServiceError::Obligation(_)));
    node.resolve_durable_obligation("ob-seal-open", 11_000, "sealed root")
        .expect("resolve seal ob");

    for i in 0..8i64 {
        let id = format!("ob-lab-{i:02}");
        node.open_durable_obligation(
            &id,
            ObligationKind::ObLab,
            RegionKind::Ingest,
            20_000 + i * 10,
        )
        .expect("open lab");
        node.resolve_durable_obligation(&id, 20_005 + i * 10, "assay certified")
            .expect("resolve lab");
    }
    assert!(
        node.obligation_segment_count() >= 3,
        "expected >= 3 rotated WAL segments, got {}",
        node.obligation_segment_count()
    );

    // 3. Escalate LedgerWriter restart intensity -> ReadOnlyDegraded persists on disk across restart!
    let writer = Child::keyed(RegionKind::LedgerWriter, cell);
    for i in 0..=RESTARTS {
        let _ = node
            .report_failure(&writer, 50_000 + (i as u64) * 1_000)
            .expect("failure step");
    }
    assert!(matches!(node.mode(), NodeMode::ReadOnlyDegraded { .. }));
    assert!(
        data_dir.join(READ_ONLY_AUDIT_MARKER_FILE).is_file(),
        "read_only_audit_required.marker must be persisted on disk"
    );
    drop(node);

    // 4. Reboot WITHOUT clearance -> stays ReadOnlyDegraded and refuses writes (exit 4)!
    let mut rebooted_no_clrn = FminedNode::boot(cfg.clone(), 90_000).expect("boot degraded");
    assert!(matches!(
        rebooted_no_clrn.mode(),
        NodeMode::ReadOnlyDegraded { failed_cell } if failed_cell == cell
    ));
    let blocked = rebooted_no_clrn
        .commit_put(cell, "k/after-reboot", b"no".to_vec(), 91_000)
        .expect_err("writes must stay refused across reboot without clearance");
    assert_eq!(blocked.exit_code(), 4);
    drop(rebooted_no_clrn);

    // 5. Reboot WITH stale/mismatched clearance -> refused with FMINE-REF-505 (exit 8)!
    let stale_clrn = RecoveryClearance::build(
        "site-rd-1",
        "fmine doctor",
        vec![],
        blake3_hash(b"wrong-ob-head"),
        1,
        1,
        0,
    )
    .expect("build stale clearance");
    let stale_path = guard.0.join("stale.clrn");
    fs::write(&stale_path, stale_clrn.to_bytes().expect("bytes")).expect("write stale");
    let mut cfg_stale = cfg.clone();
    cfg_stale.clearance_path = Some(stale_path);
    let stale_err = FminedNode::boot(cfg_stale, 95_000)
        .err()
        .expect("stale clearance must refuse boot");
    assert_eq!(stale_err.exit_code(), 8);
    assert_eq!(stale_err.to_refusal().code, "FMINE-REF-505");

    // 6. Build exact matching clearance from verified live segment & obligation heads -> unlocks Running!
    let seg_dir = data_dir.join("segments");
    let mut seg_bindings = Vec::new();
    for entry in fs::read_dir(&seg_dir).expect("read seg dir") {
        let p = entry.expect("entry").path();
        if p.extension().and_then(|e| e.to_str()) == Some("fmseg") {
            let v = verify_segment(&p).expect("verify seg");
            seg_bindings.push(VerifiedHeadBinding::new(
                v.cell_id,
                v.record_count,
                v.head_hash,
                v.mmr_root,
                v.file_sha256,
            ));
        }
    }
    let ob_inspected =
        RotatingObligationStore::inspect_dir(&data_dir.join("obligations")).expect("inspect obs");
    let valid_clrn = RecoveryClearance::build(
        "site-rd-1",
        "fmine doctor",
        seg_bindings,
        ob_inspected.head_digest,
        ob_inspected.segment_count(),
        ob_inspected.total_events(),
        ob_inspected.registry.open_obligations().len() as u64,
    )
    .expect("build matching clearance");
    let valid_path = guard.0.join("valid.clrn");
    fs::write(&valid_path, valid_clrn.to_bytes().expect("bytes")).expect("write valid");

    let mut cfg_valid = cfg.clone();
    cfg_valid.clearance_path = Some(valid_path);
    let mut recovered = FminedNode::boot(cfg_valid, 100_000).expect("valid clearance unlocks boot");
    assert_eq!(recovered.mode(), &NodeMode::Running);
    assert_eq!(
        recovered.last_clearance_digest(),
        Some(valid_clrn.clearance_digest)
    );
    let post_recovery = recovered
        .commit_put(cell, "k/recovered", b"writable-again".to_vec(), 101_000)
        .expect("writes resume after valid clearance");
    assert!(post_recovery.seq >= 2);
    assert!(
        recovered
            .status_json()
            .contains(&valid_clrn.clearance_digest.to_hex())
    );
}

#[test]
fn test_ob_lab_journal_events_persist_and_detect_overdue_sla() {
    use fmine_runtime::obligations::{ObligationJournalEvent, ObligationKind};

    let guard = temp_node_dir("ob_lab_node");
    let mut cfg = NodeConfig::new("site-lab-sla", Role::Site, guard.0.join("data")).unwrap();
    cfg.persist_segments = true;
    cfg.obligation_max_segment_bytes = 512;

    let t0 = 1_790_000_000_000_000_000_i64;
    let hour = 3_600_000_000_000_i64;
    let events = vec![
        ObligationJournalEvent::Opened {
            obligation_id: "OB-LAB/D-01/S-1".to_string(),
            kind: ObligationKind::ObLab,
            owner_region: RegionKind::Ingest,
            at_ns: t0,
        },
        ObligationJournalEvent::Opened {
            obligation_id: "OB-LAB/D-01/S-2".to_string(),
            kind: ObligationKind::ObLab,
            owner_region: RegionKind::Ingest,
            at_ns: t0,
        },
        ObligationJournalEvent::Resolved {
            obligation_id: "OB-LAB/D-01/S-1".to_string(),
            at_ns: t0 + 10 * hour,
            note: "result R-1 received".to_string(),
        },
    ];

    {
        let mut node = FminedNode::boot(cfg.clone(), 10_000).expect("boot site");
        let applied = node
            .apply_obligation_journal_events(&events)
            .expect("apply OB-LAB events");
        assert_eq!(applied, 3);
        let overdue = node
            .overdue_lab_obligations(48, t0 + 72 * hour)
            .expect("overdue query");
        assert_eq!(overdue.len(), 1);
        assert_eq!(overdue[0].obligation_id, "OB-LAB/D-01/S-2");
        assert_eq!(overdue[0].overdue_ns, 24 * hour);
        assert!(
            node.overdue_lab_obligations(48, t0 + 48 * hour)
                .expect("at exact deadline")
                .is_empty()
        );
    }

    // Reopen node from disk and confirm the overdue OB-LAB obligation survived restart.
    let reopened = FminedNode::boot(cfg, 20_000).expect("reboot site");
    let overdue = reopened
        .overdue_lab_obligations(48, t0 + 72 * hour)
        .expect("overdue after reboot");
    assert_eq!(overdue.len(), 1);
    assert_eq!(overdue[0].obligation_id, "OB-LAB/D-01/S-2");
}
