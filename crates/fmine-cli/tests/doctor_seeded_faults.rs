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

    fs::create_dir_all(dir.join("crates/demo-crate/src")).expect("mkdir demo crate");
    for (rel, body) in [
        (
            "franken-stack.lock",
            "[[foundation]]\nname = \"asupersync\"\npin = \"=0.5.0\"\n",
        ),
        ("crates/demo-crate/src/lib.rs", "pub fn ok() -> u64 { 1 }\n"),
        (
            "registries/loc_budget.toml",
            "[[crate]]\nname = \"demo-crate\"\nplanned_loc = 10\nceiling_loc = 15\n",
        ),
        (
            "registries/lifts.toml",
            "[[lift]]\ntarget = \"crates/demo-crate/src/lib.rs\"\n",
        ),
    ] {
        fs::write(dir.join(rel), body).expect("write fixture");
    }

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

fn assert_has(out: &str, needles: &str) {
    for needle in needles.split('|') {
        assert!(out.contains(needle), "missing {needle:?} in {out}");
    }
}

fn check_doctor(root: &Path, args: &[&str], needles: &str) -> String {
    let (out, code) = run_doctor(root, args);
    assert_eq!(code, 0, "doctor failed: {out}");
    assert_has(&out, needles);
    out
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

    let clean = check_doctor(root, &[], "\"healthy\":true");
    fs::rename(&path, &saved).expect("set aside the scratch workbook");
    let expected = format!(
        "\"healthy\":false|\"findings_count\":1|issuer:synthetic:{}: registered workbook was not found or could not be accessed",
        first.file_name
    );
    check_doctor(root, &[], &expected);
    fs::rename(&saved, &path).expect("restore the scratch workbook");
    assert_eq!(check_doctor(root, &[], "\"healthy\":true"), clean);
}

#[cfg(unix)]
#[test]
fn forecast_members_are_relative_sorted_and_do_not_follow_links() {
    let ws = build_clean_temp_workspace("manifest-members");
    let root = ws.0.join("forecasts");
    for name in ["z", "a"] {
        fs::create_dir_all(root.join(name)).unwrap();
        fs::write(root.join(name).join("manifest.toml"), "").unwrap();
    }
    std::os::unix::fs::symlink(&root, root.join("cycle")).unwrap();
    let (out, code) = run_doctor(&ws.0, &[]);
    assert_eq!(code, 0);
    assert_eq!(run_doctor(&ws.0, &[]).0, out);
    assert_has(
        &out,
        r#""healthy":false|"findings_count":3|"manifests":2,"manifest_paths":["a/manifest.toml","z/manifest.toml"]|excluded symbolic link"#,
    );
    assert!(fmine_public::citation::uncited(&out).is_empty());
}

#[test]
fn test_doctor_finds_seeded_faults() {
    let guard = build_clean_temp_workspace("seeded");
    let ws = &guard.0;
    let cell_id = "CELL-SITE(lumwana)";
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
    let (seg_s, ob_s) = (
        seg_path.to_string_lossy().into_owned(),
        ob_path.to_string_lossy().into_owned(),
    );
    let (hwm3, hwm1, hwm9, hwm5) = (
        format!("{cell_id}=3"),
        format!("{cell_id}=1"),
        format!("{cell_id}=9"),
        format!("{cell_id}=5"),
    );
    check_doctor(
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
        "\"healthy\":true|\"findings_count\":0|\"status\":\"caught_up\"|\"status\":\"quiescent\"|\"status\":\"healthy\"",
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
    let (torn_s, bad_j_s) = (
        torn_seg.to_string_lossy().into_owned(),
        bad_journal.to_string_lossy().into_owned(),
    );
    check_doctor(
        ws,
        &["--segment", &torn_s, "--journal", &bad_j_s],
        "\"healthy\":false|\"status\":\"torn_tail\"|chain:segment:|chain:journal:",
    );

    // 2. Seeded HWM faults + duplicate --segment anti-masking/conflict checks.
    check_doctor(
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
        "\"healthy\":false|\"status\":\"lagging\"|\"lag\":2|\"status\":\"ahead_of_authority\"|\"status\":\"unknown_authority\"",
    );
    let seg_longer = ws.join("lumwana_5.fmseg");
    write_valid_segment(&seg_longer, cell_id, 5);
    let longer_s = seg_longer.to_string_lossy().into_owned();
    check_doctor(
        ws,
        &["--segment", &torn_s, "--segment", &seg_s, "--hwm", &hwm3],
        "\"healthy\":false|\"status\":\"authority_unhealthy\"",
    );
    check_doctor(
        ws,
        &["--segment", &seg_s, "--segment", &longer_s, "--hwm", &hwm5],
        "\"healthy\":false|conflicting segment record counts|\"status\":\"authority_unhealthy\"",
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
    check_doctor(
        ws,
        &["--obligations", &leaky_s, "--obligations", &corrupt_s],
        "\"healthy\":false|\"status\":\"open_obligations\"|\"quiescent\":false|ob-tarp-99|OB-TARP|\"status\":\"corrupt\"",
    );

    // 4. Seeded LITTLE'S-LAW queue faults (PO-BED-7): ρ > 0.7, ρ >= 1.0, stalled backlog.
    check_doctor(
        ws,
        &[
            "--little-queue",
            "haul_bus:70.01:100:40",
            "--little-queue",
            "mill_plc:110:100:250",
            "--little-queue",
            "stalled_q:0:100:12",
        ],
        "\"healthy\":false|\"status\":\"over_target\"|\"status\":\"unstable\"|\"status\":\"stalled_backlog\"|\"implied_wait_s\":null",
    );

    // 5-6. Retired LOC ceiling telemetry (`DECISION-2026-12-08-loc-budget-telemetry.md`, `NB-19.1`):
    // bloat demo-crate across BOTH src/ and tests/ (verifying full-crate parity with `xtask`),
    // confirm `over_ceiling` + `telemetry_only:true` are emitted while `healthy` stays `true`,
    // then plant a real PINS fault (missing asupersync pin) and verify `healthy:false`.
    let bloated_src: String = (0..10)
        .map(|i| format!("pub const C{i}: u64 = {i};\n"))
        .collect();
    let bloated_test: String = (0..8)
        .map(|i| format!("const T{i}: u64 = {i};\n"))
        .collect();
    fs::create_dir_all(ws.join("crates/demo-crate/tests")).expect("mkdir tests");
    fs::write(ws.join("crates/demo-crate/src/lib.rs"), bloated_src).expect("bloat src");
    fs::write(ws.join("crates/demo-crate/tests/extra.rs"), bloated_test).expect("bloat test");
    let budget_out = check_doctor(
        ws,
        &[],
        "\"healthy\":true|\"findings_count\":0|\"telemetry_only\":true|\"total_actual_loc\":18|\"over_ceiling\":[\"demo-crate\"]",
    );
    assert!(
        !budget_out.contains("budget:demo-crate:"),
        "retired LOC ceiling must not emit a blocking finding: {budget_out}"
    );
    fs::write(
        ws.join("franken-stack.lock"),
        "[[foundation]]\nname = \"other\"\npin = \"0.1.0\"\n",
    )
    .expect("overwrite lock");
    check_doctor(
        ws,
        &[],
        "\"healthy\":false|\"asupersync_pin\":null|missing asupersync pin",
    );
}

#[test]
fn test_doctor_real_workspace_healthy_and_four_planted_fault_controls() {
    // 1. Real workspace root must emit `telemetry_only:true`, zero retired `budget:` findings,
    //    INV-002 all-false flags, and exact `total_actual_loc` parity with the S0 `xtask` scanner.
    //    When the gitignored Barrick workbook corpus is present (local dev checkout), `healthy:true`
    //    and `findings_count:0` must also hold.
    let real_root = real_workspace_root();
    let scan = fmine_registry::catalog::scan_workspace_loc_budgets(&real_root)
        .expect("S0 workspace LOC scan");
    let (out, code) = run_doctor(&real_root, &[]);
    assert_eq!(code, 0, "doctor failed on real workspace: {out}");
    for needle in [
        "\"telemetry_only\":true",
        &format!("\"total_actual_loc\":{}", scan.total_actual),
        "\"reserve_disclosure_claim\":false",
        "\"execution_authorized\":false",
        "\"geotechnical_signoff\":false",
        "\"regulatory_compliance_claim\":false",
    ] {
        assert!(
            out.contains(needle),
            "real workspace doctor output missing {needle}: {out}"
        );
    }
    assert!(
        !out.contains("budget:"),
        "real workspace doctor must emit zero retired budget findings: {out}"
    );
    if real_root
        .join("corpus_of_input_docs/downloaded/mine_stats/Barrick_Q3_2026_Mine_Stats.xlsx")
        .is_file()
    {
        assert_has(&out, "\"healthy\":true|\"findings_count\":0");
    }

    // 2. Four planted negative controls must each fail closed (`healthy:false` or exit 5 refusal).
    let mut jsonl_log = Vec::new();

    // (a) 1-byte registered workbook tamper.
    let g_wb = build_clean_temp_workspace("neg_wb");
    fmine_public::synthetic::write_issuer_workspace(&g_wb.0).expect("synthetic workspace");
    let profile =
        fmine_public::sources::load_issuer_profile(&g_wb.0, "synthetic").expect("profile");
    let first = &profile.sources[0];
    let wb_path = g_wb.0.join(&profile.corpus_dir).join(&first.file_name);
    check_doctor(&g_wb.0, &[], "\"healthy\":true|\"findings_count\":0");
    let mut tampered = fs::read(&wb_path).expect("read wb");
    tampered[0] ^= 0x01;
    fs::write(&wb_path, &tampered).expect("tamper wb");
    let wb_out = check_doctor(&g_wb.0, &[], "\"healthy\":false|\"digest_ok\":false");
    jsonl_log.push(format!(
        "{{\"case\":\"workbook_1byte_tamper\",\"healthy\":false,\"verdict\":\"{}\"}}",
        if wb_out.contains("\"healthy\":false") {
            "PASS"
        } else {
            "FAIL"
        }
    ));

    // (b) Broken ledger segment hash chain.
    let g_seg = build_clean_temp_workspace("neg_seg");
    let seg = g_seg.0.join("broken.fmseg");
    write_valid_segment(&seg, "CELL-NEG", 2);
    let mut seg_bytes = fs::read(&seg).expect("read seg");
    let mid = seg_bytes.len() / 2;
    seg_bytes[mid] ^= 0xff;
    fs::write(&seg, &seg_bytes).expect("corrupt seg");
    let seg_s = seg.to_string_lossy().into_owned();
    let seg_out = check_doctor(
        &g_seg.0,
        &["--segment", &seg_s],
        "\"healthy\":false|\"ok\":false",
    );
    jsonl_log.push(format!(
        "{{\"case\":\"broken_segment_chain\",\"healthy\":false,\"verdict\":\"{}\"}}",
        if seg_out.contains("\"healthy\":false") {
            "PASS"
        } else {
            "FAIL"
        }
    ));

    // (c) Open/unclosed durable OB-* obligation.
    let g_ob = build_clean_temp_workspace("neg_ob");
    let ob_path = g_ob.0.join("open.fmseg");
    {
        let mut reg = DurableObligationRegistry::create(&ob_path, "CELL-OB-NEG").expect("ob reg");
        reg.open_obligation(
            "ob-lab-77",
            ObligationKind::ObLab,
            RegionKind::Ingest,
            1_000,
        )
        .expect("open ob");
    }
    let ob_s = ob_path.to_string_lossy().into_owned();
    let ob_out = check_doctor(
        &g_ob.0,
        &["--obligations", &ob_s],
        "\"healthy\":false|\"status\":\"open_obligations\"|ob-lab-77",
    );
    jsonl_log.push(format!(
        "{{\"case\":\"open_obligation\",\"healthy\":false,\"verdict\":\"{}\"}}",
        if ob_out.contains("\"healthy\":false") {
            "PASS"
        } else {
            "FAIL"
        }
    ));

    // (d) Malformed registry (corrupt units.toml duplicate code -> exit 5 refusal).
    let g_reg = build_clean_temp_workspace("neg_reg");
    fs::write(
        g_reg.0.join("registries/units.toml"),
        "[[unit]]\ncode = \"dup\"\n[[unit]]\ncode = \"dup\"\n",
    )
    .expect("corrupt units");
    let (reg_out, reg_code) = run_doctor(&g_reg.0, &[]);
    assert_eq!(
        reg_code, 5,
        "malformed registry must refuse with exit 5: {reg_out}"
    );
    assert!(reg_out.contains("FMINE-REF-506"), "{reg_out}");
    jsonl_log.push(format!(
        "{{\"case\":\"malformed_registry\",\"exit_code\":{reg_code},\"verdict\":\"PASS\"}}"
    ));

    assert_eq!(jsonl_log.len(), 4);
    for line in &jsonl_log {
        fmine_io::omf::json::parse(line.as_bytes()).expect("valid JSONL diagnostic log");
    }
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
        "\"healthy\":true|\"findings_count\":0|\"reachable\":true|\"vver_sha256\":\"|\"CELL-SITE-DOC\"|\"telemetry_status\":",
    );

    // 1a. Live reserve_obligation & resolve_obligation over fmined.sock toggle PO-BED-5 health!
    let rsv = FminedClient::send_request(
        &sock_path,
        r#"{"op":"reserve_obligation","cell_id":"CELL-SITE-DOC","obligation_id":"OB-TARP-DOC-1"}"#,
    )
    .expect("reserve ob");
    assert_has(&rsv, "\"ok\":true");
    assert_has(
        &probe_sock(&sock_path),
        "\"healthy\":false|1 open durable obligation(s)",
    );
    let rslv = FminedClient::send_request(
        &sock_path,
        r#"{"op":"resolve_obligation","cell_id":"CELL-SITE-DOC","obligation_id":"OB-TARP-DOC-1"}"#,
    )
    .expect("resolve ob");
    assert_has(&rslv, "\"ok\":true");
    assert_has(
        &probe_sock(&sock_path),
        "\"healthy\":true|\"findings_count\":0",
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
        "\"healthy\":false|\"mode\":\"running\"|stale peer(s): peer-west",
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
        "\"healthy\":false|\"reachable\":true|\"mode\":\"read_only_degraded\"|degraded read-only mode (exit 4)",
    );

    // 3. Shut down cleanly and verify unreachable socket reports healthy:false + reachable:false.
    let _ = FminedClient::send_request(&sock_path, "{\"op\":\"shutdown\"}");
    handle.join().expect("join server");
    assert_has(
        &probe_sock(&sock_dir.join("missing.sock")),
        "\"healthy\":false|\"reachable\":false|unreachable",
    );

    // 4. --fmined-bin without --socket is a usage error (exit 2).
    let (usage_out, usage_code) = run_doctor(ws, &["--fmined-bin", "/bin/true"]);
    assert_eq!(usage_code, 2, "{usage_out}");
    assert_has(&usage_out, "--fmined-bin requires --socket");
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
        "\"healthy\":false|\"reachable\":false|invalid JSON",
    );
    assert_has(
        &run_stub(
            "multi_json.sh",
            "#!/bin/sh\ncat >/dev/null\nprintf '{\"ok\":true}\\n{\"extra\":1}\\n'\n",
        ),
        "\"healthy\":false|multi-line",
    );

    // 3. Running status + {"ok":false} on version_vector/telemetry_status + open_obligations mismatch.
    assert_has(
        &run_case(
            "err_sub.sh",
            r#"{"ok":true,"exit_code":0,"status":{"mode":"running","stale_peers":[],"open_obligations_count":2,"open_obligations":[{"cell_id":"C1","obligation_id":"OB-1"}]}}"#,
            r#"{"ok":false,"exit_code":3,"code":"FMINE-REF-207","error":"cap exceeded"}"#,
            r#"{"ok":false,"exit_code":3,"code":"FMINE-REF-208","error":"telemetry fault"}"#,
        ),
        "\"healthy\":false|\"reachable\":true|2 open durable obligation(s)|open_obligations_count (2) != open_obligations.len() (1)|version_vector returned error|telemetry_status returned error",
    );

    // 4-6. PO-BED-7 conservation/silent-drop, legacy telemetry without last_batch_offered, and malformed/omitted obligations.
    let ok_status = r#"{"ok":true,"exit_code":0,"status":{"mode":"running","stale_peers":[],"open_obligations_count":0,"open_obligations":[]}}"#;
    let ok_vv = r#"{"ok":true,"exit_code":0,"version_vector":{"cells":[]}}"#;
    let ok_tel = r#"{"ok":true,"exit_code":0,"telemetry":{"enabled":false}}"#;
    assert_has(
        &run_case(
            "bad_tel.sh",
            ok_status,
            ok_vv,
            r#"{"ok":true,"exit_code":0,"telemetry":{"enabled":true,"site_id":"s1","capacity_samples":4,"last_batch_offered":8,"total_offered":10,"total_admitted":4,"total_dropped":4,"continuity_receipts":0,"raw_ring_len":8,"raw_ring_capacity":16}}"#,
        ),
        "\"healthy\":false|PO-BED-7 telemetry conservation failure|PO-BED-7 silent telemetry drop",
    );
    assert_has(
        &run_case(
            "healthy_legacy_tel.sh",
            ok_status,
            ok_vv,
            r#"{"ok":true,"exit_code":0,"telemetry":{"enabled":true,"site_id":"s1","capacity_samples":8,"total_offered":12,"total_admitted":12,"total_dropped":0,"continuity_receipts":0,"raw_ring_len":12,"raw_ring_capacity":16}}"#,
        ),
        "\"healthy\":true|\"findings_count\":0",
    );
    assert_has(
        &run_case(
            "malformed_obs.sh",
            r#"{"ok":true,"exit_code":0,"status":{"mode":"running","stale_peers":[],"open_obligations_count":"bad","open_obligations":"bad"}}"#,
            ok_vv,
            ok_tel,
        ),
        "\"healthy\":false|malformed open_obligations_count|malformed open_obligations",
    );
    assert_has(
        &run_case(
            "omitted_cnt_obs.sh",
            r#"{"ok":true,"exit_code":0,"status":{"mode":"running","stale_peers":[],"open_obligations":[{"cell_id":"C1","obligation_id":"OB-1"}]}}"#,
            ok_vv,
            ok_tel,
        ),
        "\"healthy\":false|1 open durable obligation(s)",
    );
}

#[test]
fn test_doctor_emit_clearance_verifies_rotating_wal_and_refuses_tampered_chains() {
    use fmine_core::cert::RecoveryClearance;
    use fmine_runtime::obligations::{
        MIN_OBLIGATION_SEGMENT_BYTES, ObligationKind, RotatingObligationStore,
    };
    use fmine_runtime::region::RegionKind;

    let guard = build_clean_temp_workspace("emit_clearance");
    let ws = &guard.0;

    let seg_dir = ws.join("segments");
    fs::create_dir_all(&seg_dir).expect("mkdir segments");
    let seg_path = seg_dir.join("cell_site.fmseg");
    write_valid_segment(&seg_path, "CELL-SITE(clrn)", 2);

    let ob_dir = ws.join("obligations");
    let mut store = RotatingObligationStore::open_or_create(
        &ob_dir,
        "CELL-OB(site-clrn)",
        MIN_OBLIGATION_SEGMENT_BYTES,
    )
    .expect("create rotating ob store");
    for i in 0..8i64 {
        let id = format!("ob-seal-{i:02}");
        store
            .open_obligation(
                &id,
                ObligationKind::ObSeal,
                RegionKind::ObjectStore,
                100 + i * 10,
            )
            .expect("open");
        store.resolve(&id, 105 + i * 10, "sealed").expect("resolve");
    }
    let expected_ob_segs = store.segment_count();
    let expected_ob_head = store.head_digest().expect("head");
    assert!(expected_ob_segs >= 3);
    drop(store);

    let clrn_path = ws.join("out/node.clrn");
    let seg_s = seg_dir.to_string_lossy().into_owned();
    let ob_s = ob_dir.to_string_lossy().into_owned();
    let clrn_s = clrn_path.to_string_lossy().into_owned();

    // 1. Clean segment dir + rotating obligation WAL dir -> emits valid CLRN!
    let (out, code) = run_doctor(
        ws,
        &[
            "--segment",
            &seg_s,
            "--obligations",
            &ob_s,
            "--emit-clearance",
            &clrn_s,
            "--node-id",
            "site-clrn",
        ],
    );
    assert_eq!(code, 0, "clean doctor --emit-clearance must exit 0: {out}");
    assert_has(
        &out,
        "\"healthy\":true|\"kind\":\"rotating_wal\"|\"emitted\":true|\"node_id\":\"site-clrn\"|\"segments_bound\":1",
    );
    let clrn_bytes = fs::read(&clrn_path).expect("read clearance");
    let parsed = RecoveryClearance::from_bytes(&clrn_bytes).expect("decode clearance");
    assert_eq!(parsed.node_id, "site-clrn");
    assert_eq!(parsed.segment_heads.len(), 1);
    assert_eq!(parsed.segment_heads[0].cell_id, "CELL-SITE(clrn)");
    assert_eq!(parsed.obligation_segment_count, expected_ob_segs);
    assert_eq!(parsed.obligation_head_digest, expected_ob_head);

    // 2. Refuses to overwrite existing clearance file (FMINE-REF-507, exit 6).
    let (dup_out, dup_code) = run_doctor(
        ws,
        &[
            "--segment",
            &seg_s,
            "--obligations",
            &ob_s,
            "--emit-clearance",
            &clrn_s,
            "--node-id",
            "site-clrn",
        ],
    );
    assert_eq!(dup_code, 6, "overwrite must refuse exit 6: {dup_out}");
    assert!(dup_out.contains("FMINE-REF-507"), "{dup_out}");

    // 3. Planted negative control: 1-byte tamper in ob_000001.seg -> refuses with FMINE-REF-505 (exit 8) and writes 0 bytes!
    let seg1 = ob_dir.join("ob_000001.seg");
    let mut tampered = fs::read(&seg1).expect("read seg1");
    let mid = tampered.len() / 2;
    tampered[mid] ^= 0x01;
    fs::write(&seg1, &tampered).expect("write tamper");

    let blocked_clrn = ws.join("out/must_not_exist.clrn");
    let blocked_s = blocked_clrn.to_string_lossy().into_owned();
    let (bad_out, bad_code) = run_doctor(
        ws,
        &[
            "--segment",
            &seg_s,
            "--obligations",
            &ob_s,
            "--emit-clearance",
            &blocked_s,
            "--node-id",
            "site-clrn",
        ],
    );
    assert_eq!(bad_code, 8, "tampered WAL must refuse exit 8: {bad_out}");
    assert!(bad_out.contains("FMINE-REF-505"), "{bad_out}");
    assert!(
        !blocked_clrn.exists(),
        "refused clearance MUST write zero bytes to output path"
    );
}

#[test]
fn test_doctor_ob_lab_turnaround_sla_surfaces_overdue_samples() {
    use fmine_runtime::obligations::{
        MIN_OBLIGATION_SEGMENT_BYTES, ObligationKind, RotatingObligationStore,
    };
    use fmine_runtime::region::RegionKind;

    let guard = build_clean_temp_workspace("ob_lab_sla");
    let ws = &guard.0;

    let ob_dir = ws.join("obligations");
    let t0 = 1_790_000_000_000_000_000_i64;
    let hour = 3_600_000_000_000_i64;
    {
        let mut store = RotatingObligationStore::open_or_create(
            &ob_dir,
            "CELL-OB(node-wal)",
            MIN_OBLIGATION_SEGMENT_BYTES,
        )
        .expect("open ob wal");
        store
            .open_obligation(
                "OB-LAB/D-01/S-DONE",
                ObligationKind::ObLab,
                RegionKind::Ingest,
                t0,
            )
            .expect("open done");
        store
            .resolve("OB-LAB/D-01/S-DONE", t0 + 12 * hour, "result R-1")
            .expect("resolve done");
        store
            .open_obligation(
                "OB-LAB/D-01/S-LATE",
                ObligationKind::ObLab,
                RegionKind::Ingest,
                t0,
            )
            .expect("open late");
        store
            .open_obligation(
                "OB-LAB/D-02/S-FRESH",
                ObligationKind::ObLab,
                RegionKind::Ingest,
                t0 + 40 * hour,
            )
            .expect("open fresh");
    }

    let ob_s = ob_dir.to_string_lossy().into_owned();
    let as_of_s = (t0 + 60 * hour).to_string();
    let (out, code) = run_doctor(
        ws,
        &[
            "--obligations",
            &ob_s,
            "--ob-lab-sla-hours",
            "48",
            "--as-of-ns",
            &as_of_s,
        ],
    );
    assert_eq!(code, 0, "doctor SLA audit must exit 0: {out}");
    assert_has(
        &out,
        "\"healthy\":false|\"overdue_ob_lab_count\":1|OB-LAB/D-01/S-LATE|1 OB-LAB obligation(s) overdue past 48h turnaround SLA",
    );
    assert!(
        !out.contains("\"id\":\"OB-LAB/D-02/S-FRESH\",\"opened_at_ns\""),
        "S-FRESH opened 20h ago must NOT appear in overdue_ob_labs: {out}"
    );
}
