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

    // Epoch 2 commit succeeds.
    let r1 = node
        .commit_put(cell, "assay/002", b"au=4.1".to_vec(), 6_000)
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

fn recovery_batch(node: &FminedNode, cell: &str, mut deltas: Vec<DeltaOp>) -> DeltaBatch {
    let lease = &node.active_leases()[cell];
    let seq = node.ledger().committed_count(cell).expect("count");
    deltas.sort();
    DeltaBatch {
        format_version: FMT_LEDGER_V2,
        cell_id: cell.to_string(),
        epoch: lease.epoch,
        seq,
        prev_hash: node.ledger().head_hash(cell).expect("head"),
        anchor: LedgerAnchor {
            format_version: FMT_ANCHOR_V1,
            cell_id: cell.to_string(),
            ledger_epoch: lease.epoch,
            commit_sequence: seq,
            adapter_registry_epoch: 7,
            schema_epoch: 8,
            policy_epoch: 9,
            privacy_epoch: 10,
            residency_epoch: 11,
            state_root: sha256(b"synthetic restart fixture"),
        },
        deltas,
        witnesses: Vec::new(),
        cross_cell_refs: Vec::new(),
    }
}

fn persistent_config(dir: &std::path::Path, cell: &str) -> NodeConfig {
    let mut config = NodeConfig::new("node-recovery", Role::Site, dir).expect("config");
    config.persist_segments = true;
    config.cells = vec![cell.to_string()];
    config
}

#[test]
fn test_durable_restart_replays_history_obligations_and_historical_prefixes() {
    let guard = temp_node_dir("durable-replay");
    let cell = "CELL-EVID(recovery)";
    let config = persistent_config(&guard.0, cell);
    let mut node = FminedNode::boot(config.clone(), 0).expect("first boot");
    let lease = node.active_leases()[cell].clone();
    let first = recovery_batch(
        &node,
        cell,
        vec![
            DeltaOp::new("assay/a", DeltaKind::Put, b"original".to_vec()),
            DeltaOp::new("OB-LAB/a", DeltaKind::ReserveObligation, Vec::new()),
        ],
    );
    node.commit_batch(&lease, first, 1).expect("first batch");
    let first_prefix = node.ledger().as_of_seq(cell, 1).expect("first prefix");
    let mut second = recovery_batch(
        &node,
        cell,
        vec![DeltaOp::new("assay/a", DeltaKind::Supersede, b"corrected".to_vec())],
    );
    second.witnesses = vec![node.ledger().key_witness(cell, "assay/a").expect("witness")];
    node.commit_batch(&lease, second, 2).expect("correction");
    let witness = node.ledger().key_witness(cell, "assay/a").expect("corrected witness");
    let old_count = node.ledger().committed_count(cell).expect("count");
    let old_prefix = node.ledger().as_of_seq(cell, old_count).expect("old prefix");
    let old_batches = node.ledger().batches(cell).expect("batches").to_vec();
    let path = node.segment_path(cell).expect("path").to_path_buf();
    let old_bytes = fs::read(&path).expect("segment");
    node.shutdown();

    let mut reopened = FminedNode::boot(config.clone(), 3).expect("verified restart");
    let new_lease = reopened.active_leases()[cell].clone();
    assert_eq!(new_lease.epoch, lease.epoch + 2);
    assert_eq!(new_lease.acquired_seq, old_count + 1);
    assert_ne!(new_lease.prior_head, lease.prior_head);
    assert_eq!(reopened.ledger().as_of_seq(cell, 1).unwrap(), first_prefix);
    assert_eq!(reopened.ledger().as_of_seq(cell, old_count).unwrap(), old_prefix);
    assert_eq!(&reopened.ledger().batches(cell).unwrap()[..2], old_batches);
    assert_eq!(reopened.ledger().key_witness(cell, "assay/a").unwrap(), witness);
    assert_eq!(reopened.ledger().key_history(cell, "assay/a").unwrap().len(), 2);
    assert!(reopened.ledger().open_obligations(cell).unwrap().contains("OB-LAB/a"));
    assert!(fs::read(&path).unwrap().starts_with(&old_bytes));
    let marker = &reopened.ledger().batches(cell).unwrap()[3];
    assert_eq!(marker.anchor.policy_epoch, 9);
    assert_eq!(marker.anchor.residency_epoch, 11);
    let after_restart = fs::read(&path).unwrap();
    assert!(reopened.commit_put(cell, "assay/a", b"overwrite".to_vec(), 4).is_err());
    assert_eq!(fs::read(&path).unwrap(), after_restart);

    let finish = recovery_batch(
        &reopened,
        cell,
        vec![
            DeltaOp::new("OB-LAB/a", DeltaKind::ResolveObligation, Vec::new()),
            DeltaOp::new("assay/b", DeltaKind::Put, b"new".to_vec()),
        ],
    );
    reopened.commit_batch(&new_lease, finish, 5).expect("continue after restart");
    let final_count = reopened.ledger().committed_count(cell).unwrap();
    let final_prefix = reopened.ledger().as_of_seq(cell, final_count).unwrap();
    reopened.shutdown();
    let again = FminedNode::boot(config, 6).expect("second restart");
    assert_eq!(again.ledger().as_of_seq(cell, final_count).unwrap(), final_prefix);
    assert!(again.ledger().open_obligations(cell).unwrap().is_empty());
}

#[test]
fn test_restart_boundary_rejects_legacy_same_epoch_capability_and_persists_idle_transfers() {
    let guard = temp_node_dir("legacy-lease");
    let cell = "CELL-EVID(legacy)";
    let config = persistent_config(&guard.0, cell);
    let mut initial = FminedNode::boot(config.clone(), 0).expect("genesis");
    let path = initial.segment_path(cell).unwrap().to_path_buf();
    initial.shutdown();
    // FACT: the pre-fix daemon could issue these two transfers without persisting any batch.
    let mut legacy = fmine_ledger::l0::L0Ledger::new();
    legacy.create_cell(cell, "node-recovery").unwrap();
    legacy.transfer_lease(cell, "node-recovery").unwrap();
    let lost_lease = legacy.transfer_lease(cell, "node-recovery").unwrap();

    let mut reopened = FminedNode::boot(config.clone(), 1).expect("restart empty segment");
    let granted = reopened.active_leases()[cell].clone();
    assert_eq!(granted.epoch, lost_lease.epoch);
    assert_eq!(granted.holder_id, lost_lease.holder_id);
    assert!(granted.acquired_seq > lost_lease.acquired_seq);
    assert_ne!(granted.prior_head, lost_lease.prior_head);
    let bytes = fs::read(&path).unwrap();
    let proposed = recovery_batch(
        &reopened,
        cell,
        vec![DeltaOp::new("forbidden", DeltaKind::Put, vec![1])],
    );
    let refusal = reopened.commit_batch(&lost_lease, proposed, 2).unwrap_err();
    assert_eq!(refusal.to_refusal().code, "FMINE-REF-502");
    assert_eq!(fs::read(&path).unwrap(), bytes);
    let idle = reopened.transfer_lease(cell, "node-recovery", 3).expect("idle transfer");
    let marker = reopened.ledger().batches(cell).unwrap().last().unwrap();
    assert_eq!(marker.deltas[0].kind, DeltaKind::TransferLease);
    assert_eq!(
        fmine_ledger::cell::CellLease::from_bytes(&marker.deltas[0].payload).unwrap(),
        idle
    );
    reopened.shutdown();
    let mut again = FminedNode::boot(config.clone(), 4).expect("restart after no user write");
    assert_eq!(again.active_leases()[cell].epoch, idle.epoch + 2);
    let previous = again.active_leases()[cell].clone();
    again.shutdown();
    let final_node = FminedNode::boot(config, 5).expect("idle restart again");
    assert_eq!(final_node.active_leases()[cell].epoch, previous.epoch + 2);
}

#[test]
fn test_durable_preflight_refuses_forged_leases_and_batch_epochs_before_writing() {
    let guard = temp_node_dir("preflight");
    let cell = "CELL-EVID(preflight)";
    let mut node = FminedNode::boot(persistent_config(&guard.0, cell), 0).unwrap();
    node.commit_put(cell, "original", vec![1], 1).unwrap();
    let lease = node.active_leases()[cell].clone();
    let path = node.segment_path(cell).unwrap().to_path_buf();
    let before = fs::read(&path).unwrap();
    let proposal = recovery_batch(
        &node,
        cell,
        vec![DeltaOp::new("new", DeltaKind::Put, vec![2])],
    );
    let mut altered_sequence = lease.clone();
    altered_sequence.acquired_seq += 1;
    let mut altered_head = lease.clone();
    altered_head.prior_head = sha256(b"not the acquired head");
    for forged in [altered_sequence, altered_head] {
        let refusal = node.commit_batch(&forged, proposal.clone(), 2).unwrap_err();
        assert_eq!(refusal.to_refusal().code, "FMINE-REF-502");
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(node.ledger().committed_count(cell).unwrap(), 1);
    }
    let mut future = proposal.clone();
    future.epoch += 1;
    future.anchor.ledger_epoch = future.epoch;
    assert!(node.commit_batch(&lease, future, 3).is_err());
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(node.mode(), &NodeMode::Running);
    node.commit_batch(&lease, proposal, 4).expect("validation refusals do not poison writer");
}

#[test]
fn test_durable_replica_commits_survive_restart_and_quarantine_never_appends() {
    let guard = temp_node_dir("replica-replay");
    let cell = "CELL-EVID(replica)";
    let config = persistent_config(&guard.0, cell);
    let mut node = FminedNode::boot(config.clone(), 0).unwrap();
    let first = recovery_batch(
        &node,
        cell,
        vec![
            DeltaOp::new("replica/a", DeltaKind::Put, b"original".to_vec()),
            DeltaOp::new("OB-SYNC/a", DeltaKind::ReserveObligation, Vec::new()),
        ],
    );
    assert!(matches!(node.admit_replica(first, 1).unwrap(), AdmitOutcome::Committed { .. }));
    node.transfer_lease(cell, "node-recovery", 2).unwrap();
    let path = node.segment_path(cell).unwrap().to_path_buf();
    let bytes = fs::read(&path).unwrap();
    let mut stale = recovery_batch(
        &node,
        cell,
        vec![DeltaOp::new("stale", DeltaKind::Put, vec![0])],
    );
    stale.epoch = 1;
    stale.anchor.ledger_epoch = 1;
    assert!(matches!(node.admit_replica(stale, 3).unwrap(), AdmitOutcome::Quarantined(_)));
    assert_eq!(fs::read(&path).unwrap(), bytes);
    let duplicate = recovery_batch(
        &node,
        cell,
        vec![DeltaOp::new("replica/a", DeltaKind::Put, vec![0])],
    );
    assert!(node.admit_replica(duplicate, 4).is_err());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    let corrected = recovery_batch(
        &node,
        cell,
        vec![
            DeltaOp::new("replica/a", DeltaKind::Supersede, b"corrected".to_vec()),
            DeltaOp::new("OB-SYNC/a", DeltaKind::ResolveObligation, Vec::new()),
        ],
    );
    node.admit_replica(corrected, 5).expect("persist replica correction");
    let count = node.ledger().committed_count(cell).unwrap();
    let prior = node.ledger().as_of_seq(cell, count).unwrap();
    node.shutdown();
    let reopened = FminedNode::boot(config, 6).expect("reopen replica history");
    assert_eq!(reopened.ledger().as_of_seq(cell, count).unwrap(), prior);
    assert_eq!(reopened.ledger().key_history(cell, "replica/a").unwrap().len(), 2);
    assert!(reopened.ledger().open_obligations(cell).unwrap().is_empty());
}

#[test]
fn test_durable_recovery_refuses_locked_torn_corrupt_sealed_and_misbound_segments() {
    use fmine_ledger::segment::SemanticSegmentWriter;

    let guard = temp_node_dir("bad-recovery");
    for case in ["locked", "torn", "corrupt", "sealed", "wrong-cell"] {
        let cell = "CELL-EVID(expected)";
        let dir = guard.0.join(case);
        let config = persistent_config(&dir, cell);
        let mut node = FminedNode::boot(config.clone(), 0).unwrap();
        node.commit_put(cell, "a", b"alpha".to_vec(), 1).unwrap();
        node.commit_put(cell, "b", b"beta".to_vec(), 2).unwrap();
        let path = node.segment_path(cell).unwrap().to_path_buf();
        if case != "locked" {
            node.shutdown();
        }
        match case {
            "torn" => {
                let mut bytes = fs::read(&path).unwrap();
                bytes.push(0xaa);
                fs::write(&path, bytes).unwrap();
            }
            "corrupt" => {
                let mut bytes = fs::read(&path).unwrap();
                let at = bytes.windows(5).position(|part| part == b"alpha").unwrap();
                bytes[at] ^= 1;
                fs::write(&path, bytes).unwrap();
            }
            "sealed" => {
                SemanticSegmentWriter::open_append(&path).unwrap().seal().unwrap();
            }
            "wrong-cell" => {
                let other = dir.join("other.fmseg");
                drop(SemanticSegmentWriter::create(&other, "CELL-EVID(other)").unwrap());
                fs::write(&path, fs::read(other).unwrap()).unwrap();
            }
            _ => {}
        }
        let bytes = fs::read(&path).unwrap();
        let error = FminedNode::boot(config, 3).err().expect("must refuse unsafe reopen");
        assert!(matches!(error, ServiceError::Ledger(_) | ServiceError::Io { .. }), "{case}: {error}");
        assert_eq!(fs::read(&path).unwrap(), bytes, "{case} must not change bytes");
        if case == "locked" {
            node.commit_put(cell, "still-owned", vec![3], 4).expect("original lock holder remains usable");
        }
    }
}

#[test]
fn test_fmined_binary_reopens_existing_cell_and_continues_fencing() {
    let guard = temp_node_dir("binary-recovery");
    let cell = "CELL-EVID(binary)";
    let config = persistent_config(&guard.0, cell);
    let mut node = FminedNode::boot(config, 0).unwrap();
    node.commit_put(cell, "retained", b"payload".to_vec(), 1).unwrap();
    let path = node.segment_path(cell).unwrap().to_path_buf();
    let before = fs::read(&path).unwrap();
    node.shutdown();
    for (epoch, count) in [(3, 3), (5, 5)] {
        let output = Command::new(env!("CARGO_BIN_EXE_fmined"))
            .args(["--role", "site", "--node-id", "node-recovery", "--data-dir"])
            .arg(&guard.0)
            .args(["--cell", cell, "--once-status"])
            .output()
            .expect("run restarted daemon");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let status = String::from_utf8(output.stdout).unwrap();
        assert!(status.contains(&format!("\"epoch\":{epoch}")), "{status}");
        assert!(status.contains(&format!("\"committed_count\":{count}")), "{status}");
        assert!(fs::read(&path).unwrap().starts_with(&before));
    }
}
