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

fn run_doctor(root: &Path, extra_args: &[String]) -> (String, u8) {
    let mut args = vec!["--json".to_string(), "doctor".to_string()];
    args.extend_from_slice(extra_args);
    fmine_cli::run(&args, root)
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
    let (clean_out, clean_code) = run_doctor(
        ws,
        &[
            "--segment".into(),
            seg_path.to_string_lossy().into_owned(),
            "--obligations".into(),
            ob_path.to_string_lossy().into_owned(),
            "--hwm".into(),
            format!("{cell_id}=3"),
            "--little-queue".into(),
            "ingest_telemetry:70:100:14".into(),
        ],
    );
    assert_eq!(clean_code, 0, "clean doctor failed: {clean_out}");
    assert!(clean_out.contains("\"healthy\":true"), "{clean_out}");
    assert!(clean_out.contains("\"findings_count\":0"), "{clean_out}");
    assert!(
        clean_out.contains("\"status\":\"caught_up\""),
        "{clean_out}"
    );
    assert!(
        clean_out.contains("\"status\":\"quiescent\""),
        "{clean_out}"
    );
    assert!(clean_out.contains("\"status\":\"healthy\""), "{clean_out}");

    // 1. Seeded CHAIN faults: torn-tail segment + corrupt journal.
    let torn_seg = ws.join("torn.fmseg");
    fs::copy(&seg_path, &torn_seg).expect("copy seg");
    {
        let mut f = fs::OpenOptions::new()
            .append(true)
            .open(&torn_seg)
            .expect("open torn");
        f.write_all(&[0xDE, 0xAD, 0xBE, 0xEF, 0x01]).expect("torn");
    }
    let bad_journal = ws.join("corrupt.fjr");
    fs::write(&bad_journal, b"not-a-valid-journal-line\n").expect("write bad journal");
    let (chain_out, chain_code) = run_doctor(
        ws,
        &[
            "--segment".into(),
            torn_seg.to_string_lossy().into_owned(),
            "--journal".into(),
            bad_journal.to_string_lossy().into_owned(),
        ],
    );
    assert_eq!(chain_code, 0);
    assert!(chain_out.contains("\"healthy\":false"), "{chain_out}");
    assert!(
        chain_out.contains("\"status\":\"torn_tail\""),
        "{chain_out}"
    );
    assert!(chain_out.contains("chain:segment:"), "{chain_out}");
    assert!(chain_out.contains("chain:journal:"), "{chain_out}");

    // 2. Seeded HWM faults: lagging, ahead_of_authority, and unknown_authority.
    let (hwm_out, _) = run_doctor(
        ws,
        &[
            "--segment".into(),
            seg_path.to_string_lossy().into_owned(),
            "--hwm".into(),
            format!("{cell_id}=1"),
            "--hwm".into(),
            format!("{cell_id}=9"),
            "--hwm".into(),
            "CELL-SITE(missing)=2".into(),
        ],
    );
    assert!(hwm_out.contains("\"healthy\":false"), "{hwm_out}");
    assert!(hwm_out.contains("\"status\":\"lagging\""), "{hwm_out}");
    assert!(hwm_out.contains("\"lag\":2"), "{hwm_out}");
    assert!(
        hwm_out.contains("\"status\":\"ahead_of_authority\""),
        "{hwm_out}"
    );
    assert!(
        hwm_out.contains("\"status\":\"unknown_authority\""),
        "{hwm_out}"
    );

    // 2b. Duplicate --segment for the same cell_id must NOT let a healthy copy mask a torn one
    //     or silently overwrite a conflicting record count.
    let seg_longer = ws.join("lumwana_5.fmseg");
    write_valid_segment(&seg_longer, cell_id, 5);
    let (masked_out, _) = run_doctor(
        ws,
        &[
            "--segment".into(),
            torn_seg.to_string_lossy().into_owned(),
            "--segment".into(),
            seg_path.to_string_lossy().into_owned(),
            "--hwm".into(),
            format!("{cell_id}=3"),
        ],
    );
    assert!(masked_out.contains("\"healthy\":false"), "{masked_out}");
    assert!(
        masked_out.contains("\"status\":\"authority_unhealthy\""),
        "{masked_out}"
    );
    let (conflict_out, _) = run_doctor(
        ws,
        &[
            "--segment".into(),
            seg_path.to_string_lossy().into_owned(),
            "--segment".into(),
            seg_longer.to_string_lossy().into_owned(),
            "--hwm".into(),
            format!("{cell_id}=5"),
        ],
    );
    assert!(conflict_out.contains("\"healthy\":false"), "{conflict_out}");
    assert!(
        conflict_out.contains("conflicting segment record counts"),
        "{conflict_out}"
    );
    assert!(
        conflict_out.contains("\"status\":\"authority_unhealthy\""),
        "{conflict_out}"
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
    let (ob_out, _) = run_doctor(
        ws,
        &[
            "--obligations".into(),
            leaky_ob.to_string_lossy().into_owned(),
            "--obligations".into(),
            corrupt_ob.to_string_lossy().into_owned(),
        ],
    );
    assert!(ob_out.contains("\"healthy\":false"), "{ob_out}");
    assert!(
        ob_out.contains("\"status\":\"open_obligations\""),
        "{ob_out}"
    );
    assert!(ob_out.contains("\"quiescent\":false"), "{ob_out}");
    assert!(ob_out.contains("ob-tarp-99"), "{ob_out}");
    assert!(ob_out.contains("OB-TARP"), "{ob_out}");
    assert!(ob_out.contains("\"status\":\"corrupt\""), "{ob_out}");

    // 4. Seeded LITTLE'S-LAW queue faults (PO-BED-7): ρ = 0.7001 > 0.7, ρ = 1.10 >= 1.0, stalled backlog.
    let (little_out, _) = run_doctor(
        ws,
        &[
            "--little-queue".into(),
            "haul_bus:70.01:100:40".into(),
            "--little-queue".into(),
            "mill_plc:110:100:250".into(),
            "--little-queue".into(),
            "stalled_q:0:100:12".into(),
        ],
    );
    assert!(little_out.contains("\"healthy\":false"), "{little_out}");
    assert!(
        little_out.contains("\"status\":\"over_target\""),
        "{little_out}"
    );
    assert!(
        little_out.contains("\"status\":\"unstable\""),
        "{little_out}"
    );
    assert!(
        little_out.contains("\"status\":\"stalled_backlog\""),
        "{little_out}"
    );
    assert!(
        little_out.contains("\"implied_wait_s\":null"),
        "stalled backlog must report null implied_wait_s, not 0.0: {little_out}"
    );

    // 5. Seeded BUDGET fault: demo-crate grows past ceiling_loc = 15.
    let bloated: String = (0..25)
        .map(|i| format!("pub const C{i}: u64 = {i};\n"))
        .collect();
    fs::write(ws.join("crates/demo-crate/src/lib.rs"), bloated).expect("bloat crate");
    let (budget_out, _) = run_doctor(ws, &[]);
    assert!(budget_out.contains("\"healthy\":false"), "{budget_out}");
    assert!(
        budget_out.contains("\"over_ceiling\":[\"demo-crate\"]"),
        "{budget_out}"
    );
    assert!(budget_out.contains("budget:demo-crate:"), "{budget_out}");

    // 6. Seeded PINS fault: remove asupersync pin from franken-stack.lock.
    fs::write(
        ws.join("franken-stack.lock"),
        "[[foundation]]\nname = \"other\"\npin = \"0.1.0\"\n",
    )
    .expect("overwrite lock");
    let (pin_out, _) = run_doctor(ws, &[]);
    assert!(pin_out.contains("\"healthy\":false"), "{pin_out}");
    assert!(pin_out.contains("\"asupersync_pin\":null"), "{pin_out}");
    assert!(pin_out.contains("missing asupersync pin"), "{pin_out}");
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

    // 1. Live running daemon -> healthy:true, reachable:true, live version_vector & telemetry_status.
    let (live_out, live_code) = run_doctor(
        ws,
        &["--socket".into(), sock_path.to_string_lossy().into_owned()],
    );
    assert_eq!(live_code, 0, "live doctor failed: {live_out}");
    assert!(
        !live_out.trim().contains('\n'),
        "single-line NDJSON: {live_out}"
    );
    fmine_io::omf::json::parse(live_out.as_bytes()).expect("live doctor output must be valid JSON");
    assert!(live_out.contains("\"healthy\":true"), "{live_out}");
    assert!(live_out.contains("\"findings_count\":0"), "{live_out}");
    assert!(live_out.contains("\"reachable\":true"), "{live_out}");
    assert!(live_out.contains("\"vver_sha256\":\""), "{live_out}");
    assert!(live_out.contains("\"CELL-SITE-DOC\""), "{live_out}");
    assert!(live_out.contains("\"telemetry_status\":"), "{live_out}");

    // 1b. Escalate peer-west session past restart intensity -> stale peer reported even while running!
    {
        let mut locked = shared.lock().expect("lock node");
        let peer_child = Child::keyed(RegionKind::PeerSession, "peer-west");
        for i in 0..=RESTARTS {
            let _ = locked.report_failure(&peer_child, 50_000 + (i as u64 + 1) * 1_000);
        }
    }
    let (stale_out, stale_code) = run_doctor(
        ws,
        &["--socket".into(), sock_path.to_string_lossy().into_owned()],
    );
    assert_eq!(stale_code, 0);
    fmine_io::omf::json::parse(stale_out.as_bytes()).expect("stale output must be valid JSON");
    assert!(stale_out.contains("\"healthy\":false"), "{stale_out}");
    assert!(stale_out.contains("\"mode\":\"running\""), "{stale_out}");
    assert!(
        stale_out.contains("stale peer(s): peer-west"),
        "{stale_out}"
    );

    // 2. Escalate writer past restart intensity -> ReadOnly (exit 4) while socket stays live.
    {
        let mut locked = shared.lock().expect("lock node");
        let writer = Child::keyed(RegionKind::LedgerWriter, "CELL-SITE-DOC");
        for i in 0..=RESTARTS {
            let _ = locked.report_failure(&writer, 100_000 + (i as u64 + 1) * 1_000);
        }
    }
    let (deg_out, deg_code) = run_doctor(
        ws,
        &["--socket".into(), sock_path.to_string_lossy().into_owned()],
    );
    assert_eq!(deg_code, 0);
    fmine_io::omf::json::parse(deg_out.as_bytes()).expect("degraded output must be valid JSON");
    assert!(deg_out.contains("\"healthy\":false"), "{deg_out}");
    assert!(deg_out.contains("\"reachable\":true"), "{deg_out}");
    assert!(
        deg_out.contains("\"mode\":\"read_only_degraded\""),
        "{deg_out}"
    );
    assert!(
        deg_out.contains("degraded read-only mode (exit 4)"),
        "{deg_out}"
    );

    // 3. Shut down cleanly and verify unreachable socket reports healthy:false + reachable:false.
    let _ = FminedClient::send_request(&sock_path, "{\"op\":\"shutdown\"}");
    handle.join().expect("join server");

    let missing_sock = sock_dir.join("missing.sock");
    let (down_out, down_code) = run_doctor(
        ws,
        &[
            "--socket".into(),
            missing_sock.to_string_lossy().into_owned(),
        ],
    );
    assert_eq!(down_code, 0);
    fmine_io::omf::json::parse(down_out.as_bytes()).expect("down output must be valid JSON");
    assert!(down_out.contains("\"healthy\":false"), "{down_out}");
    assert!(down_out.contains("\"reachable\":false"), "{down_out}");
    assert!(down_out.contains("unreachable"), "{down_out}");

    // 4. --fmined-bin without --socket is a usage error (exit 2).
    let (usage_out, usage_code) = run_doctor(ws, &["--fmined-bin".into(), "/bin/true".into()]);
    assert_eq!(usage_code, 2, "{usage_out}");
    assert!(
        usage_out.contains("--fmined-bin requires --socket"),
        "{usage_out}"
    );
}

#[cfg(unix)]
#[test]
fn test_doctor_daemon_ipc_rejects_malformed_multiline_and_error_envelopes() {
    use std::os::unix::fs::PermissionsExt as _;

    let guard = build_clean_temp_workspace("ipc_malformed");
    let ws = &guard.0;
    let fake_sock = ws.join("dummy.sock");

    let write_stub = |name: &str, body: &str| -> PathBuf {
        let p = ws.join(name);
        fs::write(&p, body).expect("write stub");
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).expect("chmod");
        p
    };

    // 1. An unterminated JSON object must NOT corrupt the outer doctor JSON envelope.
    let bad_json = write_stub("bad_json.sh", "#!/bin/sh\ncat >/dev/null\necho '{'\n");
    let (out1, code1) = run_doctor(
        ws,
        &[
            "--socket".into(),
            fake_sock.to_string_lossy().into_owned(),
            "--fmined-bin".into(),
            bad_json.to_string_lossy().into_owned(),
        ],
    );
    assert_eq!(code1, 0, "{out1}");
    assert!(
        !out1.trim().contains('\n'),
        "must remain single-line NDJSON: {out1}"
    );
    fmine_io::omf::json::parse(out1.as_bytes()).expect("outer envelope must be valid JSON");
    assert!(out1.contains("\"healthy\":false"), "{out1}");
    assert!(out1.contains("\"reachable\":false"), "{out1}");
    assert!(out1.contains("invalid JSON"), "{out1}");

    // 2. Multi-line JSON must be rejected before splicing into NDJSON envelope.
    let multi = write_stub(
        "multi_json.sh",
        "#!/bin/sh\ncat >/dev/null\nprintf '{\"ok\":true}\\n{\"extra\":1}\\n'\n",
    );
    let (out2, code2) = run_doctor(
        ws,
        &[
            "--socket".into(),
            fake_sock.to_string_lossy().into_owned(),
            "--fmined-bin".into(),
            multi.to_string_lossy().into_owned(),
        ],
    );
    assert_eq!(code2, 0, "{out2}");
    assert!(
        !out2.trim().contains('\n'),
        "must remain single-line NDJSON: {out2}"
    );
    fmine_io::omf::json::parse(out2.as_bytes()).expect("outer envelope must be valid JSON");
    assert!(out2.contains("\"healthy\":false"), "{out2}");
    assert!(out2.contains("multi-line"), "{out2}");

    // 3. Running status + {"ok":false} on version_vector/telemetry_status must flag unhealthy!
    let err_sub = write_stub(
        "err_sub.sh",
        concat!(
            "#!/bin/sh\n",
            "req=$(cat)\n",
            "case \"$req\" in\n",
            "  *telemetry_status*) printf '{\"ok\":false,\"exit_code\":3,\"code\":\"FMINE-REF-208\",\"error\":\"telemetry fault\"}\\n' ;;\n",
            "  *version_vector*) printf '{\"ok\":false,\"exit_code\":3,\"code\":\"FMINE-REF-207\",\"error\":\"cap exceeded\"}\\n' ;;\n",
            "  *status*) printf '{\"ok\":true,\"exit_code\":0,\"status\":{\"mode\":\"running\",\"stale_peers\":[],\"open_obligations_count\":2}}\\n' ;;\n",
            "esac\n",
        ),
    );
    let (out3, code3) = run_doctor(
        ws,
        &[
            "--socket".into(),
            fake_sock.to_string_lossy().into_owned(),
            "--fmined-bin".into(),
            err_sub.to_string_lossy().into_owned(),
        ],
    );
    assert_eq!(code3, 0, "{out3}");
    assert!(
        !out3.trim().contains('\n'),
        "must remain single-line NDJSON: {out3}"
    );
    fmine_io::omf::json::parse(out3.as_bytes()).expect("outer envelope must be valid JSON");
    assert!(out3.contains("\"healthy\":false"), "{out3}");
    assert!(out3.contains("\"reachable\":true"), "{out3}");
    assert!(out3.contains("2 open durable obligation(s)"), "{out3}");
    assert!(out3.contains("version_vector returned error"), "{out3}");
    assert!(out3.contains("telemetry_status returned error"), "{out3}");
}
