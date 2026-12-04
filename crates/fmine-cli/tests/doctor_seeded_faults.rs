#![allow(clippy::expect_used, clippy::unwrap_used)]
//! End-to-end `BD-117` seeded-fault tests for `fmine doctor`:
//! proves `fmine doctor` detects seeded faults across ALL six planned dimensions:
//! 1. hash chains (`--segment` torn tail & `--journal` corrupt CRC);
//! 2. projection high-water marks (`--hwm` lagging, ahead of authority, and unknown cell);
//! 3. foundation pins (`franken-stack.lock` missing or missing `asupersync` pin);
//! 4. LOC budgets (`registries/loc_budget.toml` crate exceeding ceiling);
//! 5. durable obligations (`--obligations` open `OB-*` leak `PO-BED-5` and corrupt segment);
//! 6. Little's-law ingest queue audit (`--little-queue` `ρ > 0.7`, `ρ >= 1.0`, stalled backlog `PO-BED-7`).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor};
use fmine_core::hash::sha256;
use fmine_ledger::batch::{DeltaBatch, DeltaKind, DeltaOp, FMT_LEDGER_V2, GENESIS_PREV_HASH};
use fmine_ledger::segment::SemanticSegmentWriter;
use fmine_runtime::obligations::{DurableObligationRegistry, ObligationKind};
use fmine_runtime::region::RegionKind;

fn real_workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn build_clean_temp_workspace(tag: &str) -> TempDirGuard {
    let real_root = real_workspace_root();
    let dir = std::env::temp_dir().join(format!("fmine-cli-doctor-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("registries")).expect("mkdir registries");

    // Copy required core registries so RegistryCatalog::load_from_root succeeds cleanly.
    for file in [
        "units.toml",
        "crs.toml",
        "refusals.toml",
        "verbs.toml",
        "calendars.toml",
        "workspace_topology.toml",
    ] {
        let src = real_root.join("registries").join(file);
        if src.is_file() {
            fs::copy(&src, dir.join("registries").join(file)).expect("copy registry");
        }
    }

    // Minimal valid pins, budgets, and lifts for controlled fault injection.
    fs::write(
        dir.join("franken-stack.lock"),
        "[[foundation]]\nname = \"asupersync\"\npin = \"=0.5.0\"\n",
    )
    .expect("write lock");

    fs::create_dir_all(dir.join("crates/demo-crate/src")).expect("mkdir demo crate");
    fs::write(
        dir.join("crates/demo-crate/src/lib.rs"),
        "pub fn ok() -> u64 { 1 }\n",
    )
    .expect("write demo crate");
    fs::write(
        dir.join("registries/loc_budget.toml"),
        "[[crate]]\nname = \"demo-crate\"\nplanned_loc = 10\nceiling_loc = 15\n",
    )
    .expect("write loc_budget");

    fs::write(
        dir.join("registries/lifts.toml"),
        "[[lift]]\ntarget = \"crates/demo-crate/src/lib.rs\"\n",
    )
    .expect("write lifts");

    TempDirGuard(dir)
}

fn write_valid_segment(path: &Path, cell_id: &str, count: u64) {
    let mut writer = SemanticSegmentWriter::create(path, cell_id).expect("create segment");
    let mut prev_hash = GENESIS_PREV_HASH;
    for seq in 0..count {
        let batch = DeltaBatch {
            format_version: FMT_LEDGER_V2,
            cell_id: cell_id.to_string(),
            epoch: 1,
            seq,
            prev_hash,
            anchor: LedgerAnchor {
                format_version: FMT_ANCHOR_V1,
                cell_id: cell_id.to_string(),
                ledger_epoch: 1,
                commit_sequence: seq,
                adapter_registry_epoch: 1,
                schema_epoch: 1,
                policy_epoch: 1,
                privacy_epoch: 1,
                residency_epoch: 1,
                state_root: sha256(format!("{cell_id}:{seq}").as_bytes()),
            },
            deltas: vec![DeltaOp::new(
                format!("k/{seq:04}"),
                DeltaKind::Put,
                vec![seq as u8],
            )],
            witnesses: Vec::new(),
            cross_cell_refs: Vec::new(),
        };
        prev_hash = writer.append(&batch).expect("append batch");
    }
}

fn run_doctor(root: &Path, extra_args: &[&str]) -> (String, u8) {
    let mut args = vec!["--json".to_string(), "doctor".to_string()];
    args.extend(extra_args.iter().map(|s| (*s).to_string()));
    fmine_cli::run(&args, root)
}

fn assert_has(out: &str, needles: &[&str]) {
    for needle in needles {
        assert!(out.contains(needle), "missing {needle:?} in {out}");
    }
}

#[test]
fn missing_registered_workbook_changes_doctor_health_until_restored() {
    let workspace = build_clean_temp_workspace("missing-workbook");
    let root = &workspace.0;
    fmine_public::synthetic::write_issuer_workspace(root).expect("synthetic issuer workspace");
    let profile = fmine_public::sources::load_issuer_profile(root, "synthetic").expect("registry");
    let first = &profile.sources[0];
    let path = root.join(&profile.corpus_dir).join(&first.file_name);
    let saved = path.with_extension("saved");

    let (clean, code) = run_doctor(root, &[]);
    assert_eq!(code, 0);
    assert!(clean.contains("\"healthy\":true"), "{clean}");
    fs::rename(&path, &saved).expect("set aside the scratch workbook");
    let (incomplete, code) = run_doctor(root, &[]);
    assert_eq!(code, 0);
    assert!(incomplete.contains("\"healthy\":false"), "{incomplete}");
    assert!(incomplete.contains("\"findings_count\":1"), "{incomplete}");
    assert!(
        incomplete.contains(&format!(
            "issuer:synthetic:{}: registered workbook was not found or could not be accessed",
            first.file_name
        )),
        "{incomplete}"
    );
    fs::rename(&saved, &path).expect("restore the scratch workbook");
    let (restored, code) = run_doctor(root, &[]);
    assert_eq!(code, 0);
    assert_eq!(restored, clean);
}

#[test]
fn test_doctor_finds_seeded_faults() {
    let guard = build_clean_temp_workspace("seeded");
    let ws = &guard.0;
    let cell_id = "CELL-SITE(lumwana)";

    // Create a healthy 3-record FMT-SEG-1 segment and a quiescent durable OB-* obligation segment.
    let seg_path = ws.join("lumwana.fmseg");
    write_valid_segment(&seg_path, cell_id, 3);

    let ob_path = ws.join("obligations.fmseg");
    {
        let mut reg = DurableObligationRegistry::create(&ob_path, "CELL-OB(site)").expect("ob");
        reg.open_obligation(
            "ob-sync-1",
            ObligationKind::ObSyncAck,
            RegionKind::Sync,
            1_000,
        )
        .expect("open ob");
        reg.resolve("ob-sync-1", 2_000, "acked by enterprise")
            .expect("resolve ob");
    }

    // 0. Clean baseline across ALL six dimensions (including exact boundary rho == 0.70)
    //    reports healthy:true and findings_count:0.
    let seg_s = seg_path.to_string_lossy().into_owned();
    let ob_s = ob_path.to_string_lossy().into_owned();
    let (hwm3, hwm1, hwm9, hwm5) = (
        format!("{cell_id}=3"),
        format!("{cell_id}=1"),
        format!("{cell_id}=9"),
        format!("{cell_id}=5"),
    );
    let (clean_out, clean_code) = run_doctor(
        ws,
        &[
            "--segment",
            &seg_s,
            "--obligations",
            &ob_s,
            "--hwm",
            &hwm3,
            "--little-queue",
            "ingest_telemetry:70:100:14",
        ],
    );
    assert_eq!(clean_code, 0, "clean doctor failed: {clean_out}");
    assert_has(
        &clean_out,
        &[
            "\"healthy\":true",
            "\"findings_count\":0",
            "\"status\":\"caught_up\"",
            "\"status\":\"quiescent\"",
            "\"status\":\"healthy\"",
        ],
    );

    // 1. Seeded CHAIN faults: torn-tail segment + corrupt journal.
    let torn_seg = ws.join("torn.fmseg");
    fs::copy(&seg_path, &torn_seg).expect("copy seg");
    fs::OpenOptions::new()
        .append(true)
        .open(&torn_seg)
        .expect("open torn")
        .write_all(&[0xDE, 0xAD, 0xBE, 0xEF, 0x01])
        .expect("torn");
    let bad_journal = ws.join("corrupt.fjr");
    fs::write(&bad_journal, b"not-a-valid-journal-line\n").expect("write bad journal");
    let torn_s = torn_seg.to_string_lossy().into_owned();
    let bad_j_s = bad_journal.to_string_lossy().into_owned();
    let (chain_out, chain_code) = run_doctor(ws, &["--segment", &torn_s, "--journal", &bad_j_s]);
    assert_eq!(chain_code, 0);
    assert_has(
        &chain_out,
        &[
            "\"healthy\":false",
            "\"status\":\"torn_tail\"",
            "chain:segment:",
            "chain:journal:",
        ],
    );

    // 2. Seeded HWM faults: lagging, ahead_of_authority, and unknown_authority.
    let (hwm_out, _) = run_doctor(
        ws,
        &[
            "--segment",
            &seg_s,
            "--hwm",
            &hwm1,
            "--hwm",
            &hwm9,
            "--hwm",
            "CELL-SITE(missing)=2",
        ],
    );
    assert_has(
        &hwm_out,
        &[
            "\"healthy\":false",
            "\"status\":\"lagging\"",
            "\"lag\":2",
            "\"status\":\"ahead_of_authority\"",
            "\"status\":\"unknown_authority\"",
        ],
    );

    // 2b. Duplicate --segment for the same cell_id must NOT let a healthy copy mask a torn one
    //     or silently overwrite a conflicting record count.
    let seg_longer = ws.join("lumwana_5.fmseg");
    write_valid_segment(&seg_longer, cell_id, 5);
    let longer_s = seg_longer.to_string_lossy().into_owned();
    let (masked_out, _) = run_doctor(
        ws,
        &["--segment", &torn_s, "--segment", &seg_s, "--hwm", &hwm3],
    );
    assert_has(
        &masked_out,
        &["\"healthy\":false", "\"status\":\"authority_unhealthy\""],
    );
    let (conflict_out, _) = run_doctor(
        ws,
        &["--segment", &seg_s, "--segment", &longer_s, "--hwm", &hwm5],
    );
    assert_has(
        &conflict_out,
        &[
            "\"healthy\":false",
            "conflicting segment record counts",
            "\"status\":\"authority_unhealthy\"",
        ],
    );

    // 3. Seeded OBLIGATION faults (PO-BED-5): open obligation leak + corrupt obligation segment.
    let leaky_ob = ws.join("leaky_ob.fmseg");
    {
        let mut reg =
            DurableObligationRegistry::create(&leaky_ob, "CELL-OB(leak)").expect("leaky ob");
        reg.open_obligation(
            "ob-tarp-99",
            ObligationKind::ObTarp,
            RegionKind::Operations,
            5_000,
        )
        .expect("open tarp");
    }
    let corrupt_ob = ws.join("corrupt_ob.fmseg");
    fs::write(&corrupt_ob, b"corrupt-obligation-segment").expect("write corrupt ob");
    let (leaky_s, corrupt_s) = (
        leaky_ob.to_string_lossy().into_owned(),
        corrupt_ob.to_string_lossy().into_owned(),
    );
    let (ob_out, _) = run_doctor(
        ws,
        &["--obligations", &leaky_s, "--obligations", &corrupt_s],
    );
    assert_has(
        &ob_out,
        &[
            "\"healthy\":false",
            "\"status\":\"open_obligations\"",
            "\"quiescent\":false",
            "ob-tarp-99",
            "OB-TARP",
            "\"status\":\"corrupt\"",
        ],
    );

    // 4. Seeded LITTLE'S-LAW queue faults (PO-BED-7): ρ = 0.7001 > 0.7, ρ = 1.10 >= 1.0, stalled backlog.
    let (little_out, _) = run_doctor(
        ws,
        &[
            "--little-queue",
            "haul_bus:70.01:100:40",
            "--little-queue",
            "mill_plc:110:100:250",
            "--little-queue",
            "stalled_q:0:100:12",
        ],
    );
    assert_has(
        &little_out,
        &[
            "\"healthy\":false",
            "\"status\":\"over_target\"",
            "\"status\":\"unstable\"",
            "\"status\":\"stalled_backlog\"",
            "\"implied_wait_s\":null",
        ],
    );

    // 5. Seeded BUDGET fault: demo-crate grows past ceiling_loc = 15.
    let bloated: String = (0..25)
        .map(|i| format!("pub const C{i}: u64 = {i};\n"))
        .collect();
    fs::write(ws.join("crates/demo-crate/src/lib.rs"), bloated).expect("bloat crate");
    let (budget_out, _) = run_doctor(ws, &[]);
    assert_has(
        &budget_out,
        &[
            "\"healthy\":false",
            "\"over_ceiling\":[\"demo-crate\"]",
            "budget:demo-crate:",
        ],
    );

    // 6. Seeded PINS fault: remove asupersync pin from franken-stack.lock.
    fs::write(
        ws.join("franken-stack.lock"),
        "[[foundation]]\nname = \"other\"\npin = \"0.1.0\"\n",
    )
    .expect("overwrite lock");
    let (pin_out, _) = run_doctor(ws, &[]);
    assert_has(
        &pin_out,
        &[
            "\"healthy\":false",
            "\"asupersync_pin\":null",
            "missing asupersync pin",
        ],
    );
}

#[cfg(unix)]
#[test]
fn test_doctor_live_socket_probes_running_degraded_and_unreachable_daemon() {
    use std::os::unix::fs::DirBuilderExt as _;
    use std::sync::{Arc, Mutex};
    use std::thread;

    use fmine_runtime::region::Role;
    use fmine_runtime::supervise::{Child, RESTARTS};
    use fmine_service::config::NodeConfig;
    use fmine_service::node::FminedNode;
    use fmine_service::socket::{FminedClient, FminedServer};

    let guard = build_clean_temp_workspace("live_socket");
    let ws = &guard.0;

    // Short /tmp Unix socket directory so SUN_LEN is never exceeded on remote build hosts.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("unix epoch")
        .as_nanos();
    let sock_dir =
        PathBuf::from("/tmp").join(format!("fm-doc-sock-{}-{stamp}", std::process::id()));
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&sock_dir)
        .expect("create private socket dir");
    let _sock_guard = TempDirGuard(sock_dir.clone());
    let sock_path = sock_dir.join("fmined.sock");

    let mut cfg = NodeConfig::new("site-doctor-01", Role::Site, ws.join("node-data")).expect("cfg");
    cfg.cells = vec!["CELL-SITE-DOC".to_string()];
    cfg.peers = vec!["peer-west".to_string()];
    cfg.socket_path = sock_path.clone();

    let mut node = FminedNode::boot(cfg, 1_000).expect("boot");
    node.commit_put("CELL-SITE-DOC", "k1", b"v1".to_vec(), 2_000)
        .expect("commit");

    let shared = Arc::new(Mutex::new(node));
    let server = FminedServer::bind(Arc::clone(&shared)).expect("bind socket");
    let handle = thread::spawn(move || server.serve_until_shutdown().expect("serve"));

    let probe_sock = |p: &Path| -> String {
        let s = p.to_string_lossy();
        let (out, code) = run_doctor(ws, &["--socket", &s]);
        assert_eq!(code, 0, "doctor failed: {out}");
        assert!(!out.trim().contains('\n'), "single-line NDJSON: {out}");
        fmine_io::omf::json::parse(out.as_bytes()).expect("doctor output must be valid JSON");
        out
    };

    // 1. Live running daemon -> healthy:true, reachable:true, live version_vector & telemetry_status.
    assert_has(
        &probe_sock(&sock_path),
        &[
            "\"healthy\":true",
            "\"findings_count\":0",
            "\"reachable\":true",
            "\"vver_sha256\":\"",
            "\"CELL-SITE-DOC\"",
            "\"telemetry_status\":",
        ],
    );

    // 1b. Escalate peer-west session past restart intensity -> stale peer reported even while running!
    {
        let mut locked = shared.lock().expect("lock node");
        let peer_child = Child::keyed(RegionKind::PeerSession, "peer-west");
        for i in 0..=RESTARTS {
            let _ = locked.report_failure(&peer_child, 50_000 + (i as u64 + 1) * 1_000);
        }
    }
    assert_has(
        &probe_sock(&sock_path),
        &[
            "\"healthy\":false",
            "\"mode\":\"running\"",
            "stale peer(s): peer-west",
        ],
    );

    // 2. Escalate writer past restart intensity -> ReadOnly (exit 4) while socket stays live.
    {
        let mut locked = shared.lock().expect("lock node");
        let writer = Child::keyed(RegionKind::LedgerWriter, "CELL-SITE-DOC");
        for i in 0..=RESTARTS {
            let _ = locked.report_failure(&writer, 100_000 + (i as u64 + 1) * 1_000);
        }
    }
    assert_has(
        &probe_sock(&sock_path),
        &[
            "\"healthy\":false",
            "\"reachable\":true",
            "\"mode\":\"read_only_degraded\"",
            "degraded read-only mode (exit 4)",
        ],
    );

    // 3. Shut down cleanly and verify unreachable socket reports healthy:false + reachable:false.
    let _ = FminedClient::send_request(&sock_path, "{\"op\":\"shutdown\"}");
    handle.join().expect("join server");
    assert_has(
        &probe_sock(&sock_dir.join("missing.sock")),
        &["\"healthy\":false", "\"reachable\":false", "unreachable"],
    );

    // 4. --fmined-bin without --socket is a usage error (exit 2).
    let (usage_out, usage_code) = run_doctor(ws, &["--fmined-bin", "/bin/true"]);
    assert_eq!(usage_code, 2, "{usage_out}");
    assert_has(&usage_out, &["--fmined-bin requires --socket"]);
}

#[cfg(unix)]
#[test]
fn test_doctor_daemon_ipc_rejects_malformed_multiline_and_error_envelopes() {
    use std::os::unix::fs::PermissionsExt as _;

    let guard = build_clean_temp_workspace("ipc_malformed");
    let ws = &guard.0;
    let fake_sock_s = ws.join("dummy.sock").to_string_lossy().into_owned();
    let run_stub = |name: &str, body: &str| -> String {
        let p = ws.join(name);
        fs::write(&p, body).expect("write stub");
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).expect("chmod");
        let p_s = p.to_string_lossy();
        let (out, code) = run_doctor(ws, &["--socket", &fake_sock_s, "--fmined-bin", &p_s]);
        assert_eq!(code, 0, "{out}");
        assert!(!out.trim().contains('\n'), "single-line NDJSON: {out}");
        fmine_io::omf::json::parse(out.as_bytes()).expect("outer envelope valid JSON");
        out
    };
    let run_case = |name: &str, status: &str, vv: &str, tel: &str| -> String {
        let script = format!(
            "#!/bin/sh\nreq=$(cat)\ncase \"$req\" in\n  *telemetry_status*) printf '{tel}\\n' ;;\n  *version_vector*) printf '{vv}\\n' ;;\n  *status*) printf '{status}\\n' ;;\nesac\n"
        );
        run_stub(name, &script)
    };

    // 1-2. Unterminated JSON & multi-line JSON must NOT corrupt the outer doctor JSON envelope.
    assert_has(
        &run_stub("bad_json.sh", "#!/bin/sh\ncat >/dev/null\necho '{'\n"),
        &["\"healthy\":false", "\"reachable\":false", "invalid JSON"],
    );
    assert_has(
        &run_stub(
            "multi_json.sh",
            "#!/bin/sh\ncat >/dev/null\nprintf '{\"ok\":true}\\n{\"extra\":1}\\n'\n",
        ),
        &["\"healthy\":false", "multi-line"],
    );

    // 3. Running status + {"ok":false} on version_vector/telemetry_status + open_obligations mismatch.
    assert_has(
        &run_case(
            "err_sub.sh",
            r#"{"ok":true,"exit_code":0,"status":{"mode":"running","stale_peers":[],"open_obligations_count":2,"open_obligations":[{"cell_id":"C1","obligation_id":"OB-1"}]}}"#,
            r#"{"ok":false,"exit_code":3,"code":"FMINE-REF-207","error":"cap exceeded"}"#,
            r#"{"ok":false,"exit_code":3,"code":"FMINE-REF-208","error":"telemetry fault"}"#,
        ),
        &[
            "\"healthy\":false",
            "\"reachable\":true",
            "2 open durable obligation(s)",
            "open_obligations_count (2) != open_obligations.len() (1)",
            "version_vector returned error",
            "telemetry_status returned error",
        ],
    );

    // 4. PO-BED-7 silent drop & conservation failure inside ok=true telemetry_status must flag unhealthy!
    let ok_status = r#"{"ok":true,"exit_code":0,"status":{"mode":"running","stale_peers":[],"open_obligations_count":0,"open_obligations":[]}}"#;
    let ok_vv = r#"{"ok":true,"exit_code":0,"version_vector":{"cells":[]}}"#;
    assert_has(
        &run_case(
            "bad_tel.sh",
            ok_status,
            ok_vv,
            r#"{"ok":true,"exit_code":0,"telemetry":{"enabled":true,"site_id":"s1","capacity_samples":4,"last_batch_offered":8,"total_offered":10,"total_admitted":4,"total_dropped":4,"continuity_receipts":0,"raw_ring_len":8,"raw_ring_capacity":16}}"#,
        ),
        &[
            "\"healthy\":false",
            "PO-BED-7 telemetry conservation failure",
            "PO-BED-7 silent telemetry drop",
        ],
    );

    // 5. Cumulative total_offered > capacity_samples without last_batch_offered is NOT a drop!
    assert_has(
        &run_case(
            "healthy_legacy_tel.sh",
            ok_status,
            ok_vv,
            r#"{"ok":true,"exit_code":0,"telemetry":{"enabled":true,"site_id":"s1","capacity_samples":8,"total_offered":12,"total_admitted":12,"total_dropped":0,"continuity_receipts":0,"raw_ring_len":12,"raw_ring_capacity":16}}"#,
        ),
        &["\"healthy\":true", "\"findings_count\":0"],
    );
}
