//! `BD-245` (`INT-FTUI-001`, plan §30.3) integration tests:
//! - Live `INT-FTUI-001` gate against `registries/verbs.toml` + planted drift mutants.
//! - Live `FminedNode` & `FminedServer` Unix-socket polling via `FminedClient` (including
//!   read-only degraded mode exit 4).
//! - Real wiring to `fmine-sync::version_vector::detect_lag`, `fmine-telemetry::backpressure`
//!   `ContinuityReceipt` verification (and tamper refusal `FMINE-REF-505`), `fmine-runtime`
//!   `ObligationRegistry`, read-only posting slots, and `fmine-evidence::CATALOG` refusals.
//! - `INV-002`, `INV-007` MNPI/venture walls (`FMINE-REF-301`/`302`), ANSI escape injection
//!   neutralization, narrow viewport width bounds, and live `fmine-tui` binary execution.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use fmine_claim::{Confidentiality, LabelRegistry};
use fmine_core::hash::sha256;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_runtime::obligations::{ObligationKind, ObligationRegistry};
use fmine_runtime::region::{RegionKind, Role};
use fmine_runtime::supervise::Child;
use fmine_service::config::NodeConfig;
use fmine_service::node::FminedNode;
use fmine_sync::version_vector::{CellWatermark, VersionVector, detect_lag};
use fmine_telemetry::backpressure::{ContinuityReceipt, DropReason, IngestPolicy};
use fmine_telemetry::segment::TelemetrySample;
use fmine_tui::gate::{REFERENCED_READ_VERBS, VERBS_REGISTRY_REL_PATH};
use fmine_tui::render::FORBIDDEN_ALT_SCREEN_SEQUENCES;
use fmine_tui::snapshot::{RHO_BPS_SCALE, compute_rho_bps};
use fmine_tui::{
    IngestSiteRow, ObligationQueueSummary, OpsApp, OpsSnapshot, PostingSlotRow, PostingSlotState,
    RefusalRow, RenderMode, Severity, SyncCellRow, TUI_NO_CLAIM, TuiAction, TuiPanel,
    UpdateOutcome, demo_synthetic_snapshot, parse_fmined_live_ipc_json, parse_fmined_status_json,
    parse_key_bytes, render_frame, render_inline_update, sanitize_terminal_text,
    snapshot_from_fmined_node, verify_int_ftui_001, verify_workspace_int_ftui_001,
};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn test_int_ftui_001_workspace_gate_and_planted_mutants() {
    let root = workspace_root();
    let report = verify_workspace_int_ftui_001(&root).expect("verify INT-FTUI-001");
    report
        .require_passed()
        .expect("live workspace INT-FTUI-001 gate must pass");
    assert!(report.passed);
    assert_eq!(report.panels_checked, TuiPanel::ALL.len());
    assert_eq!(report.referenced_verbs_checked, REFERENCED_READ_VERBS.len());

    // Determinism check (INV-010).
    let report2 = verify_workspace_int_ftui_001(&root).expect("verify 2");
    assert_eq!(report.gate_digest, report2.gate_digest);

    let reg_bytes =
        std::fs::read(root.join(VERBS_REGISTRY_REL_PATH)).expect("read registries/verbs.toml");
    let snap = demo_synthetic_snapshot(1_780_000_000_000_000_000).expect("demo snapshot");

    // Mutant 1: referencing a mutates_authority=true verb fails INT-FTUI-001.
    let m1 = verify_int_ftui_001(&reg_bytes, &["doctor", "assure public"], &snap);
    assert!(!m1.passed);
    assert!(
        m1.violations
            .iter()
            .any(|v| v.subject == "assure public" && v.detail.contains("mutates_authority=true"))
    );
    assert_eq!(
        m1.require_passed().expect_err("mutant 1 refuses").code,
        RefusalCode::NumericalCertificateFailed207.as_str()
    );

    // Mutant 2: referencing an unregistered verb fails INT-FTUI-001.
    let m2 = verify_int_ftui_001(&reg_bytes, &["ghost verb"], &snap);
    assert!(!m2.passed);
    assert!(
        m2.violations
            .iter()
            .any(|v| v.subject == "ghost verb" && v.detail.contains("absent"))
    );

    // Mutant 3: INV-002 flag tampered to true fails gate.
    let mut bad_inv002 = snap.clone();
    bad_inv002.execution_authorized = true;
    let m3 = verify_int_ftui_001(&reg_bytes, &REFERENCED_READ_VERBS, &bad_inv002);
    assert!(!m3.passed);
    assert!(m3.violations.iter().any(|v| v.rule == "INV-002"));

    // Mutant 4: unregistered refusal code fails gate.
    let mut bad_ref = snap;
    bad_ref.refusals.push(RefusalRow {
        seq: 99,
        occurred_at_ns: 1000,
        subsystem: "Adit".to_string(),
        code: ["FMINE", "REF", "999"].join("-"),
        exit_code: 3,
        what: "bogus".to_string(),
        fix: "none".to_string(),
    });
    let m4 = verify_int_ftui_001(&reg_bytes, &REFERENCED_READ_VERBS, &bad_ref);
    assert!(!m4.passed);
    assert!(
        m4.violations
            .iter()
            .any(|v| v.detail.contains("unregistered refusal code"))
    );
}

#[test]
fn test_all_five_panels_sync_lag_ingest_rho_obligations_posting_and_refusals() {
    let now_ns: i64 = 1_000_000_000_000;
    let mut local = VersionVector::new();
    let mut remote = VersionVector::new();
    let h1 = sha256(b"h1");
    let h2 = sha256(b"h2");
    let h3 = sha256(b"h3");
    local.upsert(CellWatermark {
        cell_id: "CELL-SITE(lumwana)".into(),
        epoch: 2,
        commit_seq: 10,
        mmr_root: h1,
        last_contact_ns: now_ns - 1_000_000_000,
    });
    remote.upsert(CellWatermark {
        cell_id: "CELL-SITE(lumwana)".into(),
        epoch: 2,
        commit_seq: 10,
        mmr_root: h1,
        last_contact_ns: now_ns - 1_000_000_000,
    });
    local.upsert(CellWatermark {
        cell_id: "CELL-SITE(pv)".into(),
        epoch: 1,
        commit_seq: 5,
        mmr_root: h2,
        last_contact_ns: now_ns - 1_000_000_000,
    });
    remote.upsert(CellWatermark {
        cell_id: "CELL-SITE(pv)".into(),
        epoch: 1,
        commit_seq: 5,
        mmr_root: h3,
        last_contact_ns: now_ns - 1_000_000_000,
    });

    let lag = detect_lag(&local, &remote, now_ns, 60_000_000_000);
    let sync_rows = SyncCellRow::from_lag_report(&lag, &local, &remote);
    assert_eq!(sync_rows.len(), 2);
    assert_eq!(sync_rows[0].severity, Severity::Nominal);
    assert_eq!(sync_rows[1].severity, Severity::Critical);
    assert!(sync_rows[1].status_label.starts_with("diverged"));

    // Fixed-point rho arithmetic checks.
    assert_eq!(compute_rho_bps(0, 500), 0);
    assert_eq!(compute_rho_bps(250, 500), 5_000);
    assert_eq!(compute_rho_bps(500, 500), RHO_BPS_SCALE);
    assert_eq!(compute_rho_bps(640, 500), 12_800);
    assert_eq!(compute_rho_bps(u64::MAX, 1), u32::MAX);

    // ContinuityReceipt tamper MUST refuse with FMINE-REF-505.
    let mut dropped_by_sig = BTreeMap::new();
    dropped_by_sig.insert(7u32, 40u64);
    let mut receipt = ContinuityReceipt {
        site_id: "lumwana-mill".to_string(),
        receipt_seq: 1,
        early_sealed_segment_root: sha256(b"seg1"),
        window_start_ns: 10,
        window_end_ns: 20,
        total_offered: 100,
        admitted_count: 60,
        dropped_count: 40,
        downsample_stride: 2,
        drop_reason: DropReason::QueueOverloadDownsampled,
        ring_retained_count: 100,
        dropped_by_signal: dropped_by_sig,
        receipt_digest: fmine_core::Digest32([0u8; 32]),
    };
    receipt.receipt_digest = receipt.compute_digest().expect("digest");
    let ok_ingest =
        IngestSiteRow::from_receipts("lumwana-mill", 80, 100, &[receipt.clone()], 100, 200)
            .expect("verified receipt accepted");
    assert_eq!(ok_ingest.rho_display(), "1.25");
    assert_eq!(ok_ingest.severity, Severity::Critical);

    let mut tampered = receipt;
    tampered.dropped_count = 39; // breaks conservation & digest
    let err = IngestSiteRow::from_receipts("lumwana-mill", 80, 100, &[tampered], 100, 200)
        .expect_err("tampered ContinuityReceipt must refuse");
    assert_eq!(err.code, RefusalCode::DigestMismatch505.as_str());

    // Durable obligations wired from ObligationRegistry.
    let mut reg = ObligationRegistry::new();
    reg.open(
        "ob-1",
        ObligationKind::ObTarp,
        RegionKind::Operations,
        now_ns - 5_000_000_000,
    )
    .expect("open ob-1");
    reg.open(
        "ob-2",
        ObligationKind::ObSyncAck,
        RegionKind::Sync,
        now_ns - 500_000_000_000,
    )
    .expect("open ob-2");
    reg.resolve("ob-2", now_ns - 100_000_000_000, "acked")
        .expect("resolve ob-2");
    let ob_summary = ObligationQueueSummary::from_registry(&reg, now_ns, 60_000_000_000);
    assert_eq!(ob_summary.total_open, 1);
    assert_eq!(ob_summary.total_resolved, 1);
    assert_eq!(ob_summary.open_items[0].kind_code, "OB-TARP");
    assert_eq!(ob_summary.open_items[0].severity, Severity::Critical);

    let snap = OpsSnapshot::build(
        "node-lumwana",
        "site",
        "running",
        None,
        1,
        vec!["Process".into(), "Ingest".into(), "Sync".into()],
        vec![],
        now_ns,
        false,
        Confidentiality::public(),
        sync_rows,
        vec![ok_ingest],
        ob_summary,
        vec![PostingSlotRow {
            slot_id: "SLOT-1".into(),
            site_id: "lumwana".into(),
            period: "2026Q2".into(),
            state: PostingSlotState::Prepared,
            ob_post_id: Some("ob-post-1".into()),
            entry_ref: None,
            certificate_digest_short: None,
            refusal_code: None,
        }],
        vec![RefusalRow::from_refusal(
            1,
            now_ns,
            "Sync",
            &Refusal::new(
                RefusalCode::StaleAnchor502,
                "peer diverged on CELL-SITE(pv)",
            ),
        )],
    )
    .expect("snapshot");

    // Verify navigation, inline redraw without alt-screen, and narrow 40x12 viewport width bounds!
    let mut app = OpsApp::new(
        snap,
        Confidentiality::public(),
        40,
        12,
        RenderMode::InlineAnsi,
    )
    .expect("narrow app");
    let mut prev = 0usize;
    for panel in TuiPanel::ALL {
        assert_eq!(
            app.update(TuiAction::SelectPanel(panel)).expect("select"),
            UpdateOutcome::Redraw
        );
        let frame = render_frame(&app).expect("render narrow");
        assert_eq!(frame.plain_lines.len(), 12);
        for line in &frame.plain_lines {
            assert!(
                line.chars().count() <= 40,
                "plain line exceeded 40 cols: {line:?}"
            );
        }
        let stream = render_inline_update(&frame, prev, true);
        if prev > 0 {
            assert!(stream.starts_with("\x1b[12A\r\x1b[J"));
        }
        for seq in FORBIDDEN_ALT_SCREEN_SEQUENCES {
            assert!(!stream.contains(seq), "forbidden alt-screen escape {seq:?}");
        }
        prev = frame.plain_lines.len();
    }

    assert_eq!(
        parse_key_bytes(b"3"),
        Some(TuiAction::SelectPanel(TuiPanel::IngestRho))
    );
    assert_eq!(parse_key_bytes(b"\x1b[B"), Some(TuiAction::SelectNextRow));
    assert_eq!(parse_key_bytes(b"q"), Some(TuiAction::Quit));
}

#[test]
fn test_inv007_mnpi_and_venture_walls_plus_ansi_escape_injection_defense() {
    let now_ns = 1_780_000_000_000_000_000;
    let labels = LabelRegistry::new(["NGM", "KIBALI"], ["W-FOURMILE"]).expect("labels");
    let wall = labels.wall("W-FOURMILE").expect("wall");
    let ngm = labels.venture("NGM").expect("ngm");
    let kibali = labels.venture("KIBALI").expect("kibali");

    // 1. MNPI wall refuses public session (FMINE-REF-301), admits cleared session.
    let mut mnpi_snap = demo_synthetic_snapshot(now_ns).expect("demo");
    mnpi_snap.confidentiality = Confidentiality::mnpi(wall.clone());
    let err = OpsApp::new(
        mnpi_snap.clone(),
        Confidentiality::public(),
        120,
        24,
        RenderMode::PlainText,
    )
    .expect_err("public session refused on MNPI snapshot");
    assert_eq!(err.code, RefusalCode::MnpiWall301.as_str());
    assert!(
        OpsApp::new(
            mnpi_snap,
            Confidentiality::mnpi(wall),
            120,
            24,
            RenderMode::PlainText,
        )
        .is_ok()
    );

    // 2. Cross-venture wall refuses wrong JV partner (FMINE-REF-302).
    let mut jv_snap = demo_synthetic_snapshot(now_ns).expect("demo");
    jv_snap.confidentiality = Confidentiality::venture(kibali);
    let err2 = OpsApp::new(
        jv_snap,
        Confidentiality::venture(ngm),
        120,
        24,
        RenderMode::PlainText,
    )
    .expect_err("NGM clearance refused on Kibali snapshot");
    assert_eq!(err2.code, RefusalCode::VentureWall302.as_str());

    // 3. ANSI escape injection in untrusted node_id/cell_id/refusal text is neutralized.
    let hostile_snap = OpsSnapshot::build(
        "node\x1b[?1049h-evil\x1b]0;pwn\x07",
        "site",
        "running",
        None,
        0,
        vec![],
        vec![],
        now_ns,
        false,
        Confidentiality::public(),
        vec![],
        vec![],
        ObligationQueueSummary::empty(),
        vec![],
        vec![RefusalRow::from_refusal(
            1,
            now_ns,
            "Adit",
            &Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "bad\x1b[2J\x1b[?1049h\r\nvalue",
            ),
        )],
    )
    .expect("hostile snap");
    let mut app = OpsApp::new(
        hostile_snap,
        Confidentiality::public(),
        180,
        24,
        RenderMode::PlainText,
    )
    .expect("app");
    app.update(TuiAction::SelectPanel(TuiPanel::Refusals))
        .expect("select refusals");
    let frame = render_frame(&app).expect("render");
    assert!(!frame.rendered.contains('\x1b'));
    assert!(!frame.rendered.contains('\x07'));
    assert!(!frame.rendered.contains('\r'));
    assert_eq!(sanitize_terminal_text("a\x1b[31mb\x1b]0;x\x07c"), "abc");

    // 4. parse_fmined_status_json refuses INV-002 poison AND negative integer counters.
    let poison = r#"{"ok":true,"exit_code":0,"status":{"schema":"fmine.fmined.status.v1","node_id":"n1","role":"site","mode":"running","read_only_cell":null,"restarts_total":0,"running_regions":[],"stale_peers":[],"leases":[],"open_obligations_count":0,"flags":{"reserve_disclosure_claim":false,"execution_authorized":true,"geotechnical_signoff":false,"regulatory_compliance_claim":false}}}"#;
    let err3 = parse_fmined_status_json(poison, now_ns).expect_err("INV-002 poison refused");
    assert_eq!(
        err3.code,
        RefusalCode::NumericalCertificateFailed207.as_str()
    );

    let neg_epoch = r#"{"ok":true,"exit_code":0,"status":{"schema":"fmine.fmined.status.v1","node_id":"n1","role":"site","mode":"running","read_only_cell":null,"restarts_total":0,"running_regions":[],"stale_peers":[],"leases":[{"cell_id":"C1","epoch":-1,"holder_id":"h","committed_count":0,"head_hash":"","mmr_root":""}],"open_obligations_count":0,"flags":{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false}}}"#;
    let err4 = parse_fmined_status_json(neg_epoch, now_ns).expect_err("negative epoch refused");
    assert_eq!(err4.code, RefusalCode::OutsidePhysicalDomain109.as_str());

    // 5. Sliding viewport window scrolls cleanly when selected_row exceeds visible table height.
    let many_cells: Vec<SyncCellRow> = (0..15)
        .map(|i| SyncCellRow {
            cell_id: format!("CELL-{i:02}"),
            epoch: 1,
            local_seq: i as u64,
            remote_seq: i as u64,
            missing_batches: 0,
            status_label: "in_sync".to_string(),
            stale_age_ms: None,
            mmr_root_short: "abcdef012345".to_string(),
            holder_id: "h1".to_string(),
            severity: Severity::Nominal,
        })
        .collect();
    let big_snap = OpsSnapshot::build(
        "node-scroll",
        "site",
        "running",
        None,
        0,
        vec![],
        vec![],
        now_ns,
        false,
        Confidentiality::public(),
        many_cells,
        vec![],
        ObligationQueueSummary::empty(),
        vec![],
        vec![],
    )
    .expect("big snap");
    let mut scroll_app = OpsApp::new(
        big_snap,
        Confidentiality::public(),
        100,
        12,
        RenderMode::PlainText,
    )
    .expect("scroll app");
    scroll_app
        .update(TuiAction::SelectPanel(TuiPanel::SyncLag))
        .expect("select sync");
    for _ in 0..14 {
        scroll_app
            .update(TuiAction::SelectNextRow)
            .expect("next row");
    }
    assert_eq!(scroll_app.selected_row(), 14);
    let scrolled_frame = render_frame(&scroll_app).expect("render scrolled");
    assert!(
        scrolled_frame.rendered.contains("CELL-14"),
        "scrolled viewport must display selected row CELL-14: {}",
        scrolled_frame.rendered
    );
}

#[test]
fn test_live_fmined_node_and_unix_socket_polling_including_degraded_mode() {
    struct TestDir(PathBuf);
    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("current time after Unix epoch")
        .as_nanos();
    let name = format!("fmine-tui-{}-{stamp}", std::process::id());
    let tmp = std::env::temp_dir().join(&name);
    std::fs::create_dir(&tmp).expect("create test data directory");
    let tmp = TestDir(tmp);

    #[cfg(unix)]
    let socket_dir = {
        use std::os::unix::fs::DirBuilderExt;

        // Socket addresses must stay short even when the runner's temp root is deeply nested.
        let dir = PathBuf::from("/tmp").join(format!("{name}-ipc"));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .expect("create private Unix socket directory");
        TestDir(dir)
    };
    #[cfg(unix)]
    let sock_path = socket_dir.0.join("fmined.sock");

    let mut cfg = NodeConfig::new("node-site-carlin", Role::Site, tmp.0.join("data"))
        .expect("build NodeConfig");
    #[cfg(unix)]
    cfg.socket_path.clone_from(&sock_path);
    cfg.cells = vec![
        "CELL-SITE(carlin)".to_string(),
        "CELL-SITE(cortez)".to_string(),
    ];
    cfg.peers = vec!["peer-enterprise".to_string()];
    cfg.persist_segments = false;
    let mut node = FminedNode::boot(cfg, 1_000).expect("boot FminedNode");
    node.commit_put("CELL-SITE(carlin)", "k1", b"v1".to_vec(), 2_000)
        .expect("commit put");
    // Reserve a durable OB-TARP obligation in CELL-SITE(carlin) so Panel 3 carries live ledger state.
    node.commit_reserve_obligation(
        "CELL-SITE(carlin)",
        "OB-TARP-001",
        b"tsf_piezo_alert".to_vec(),
        2_500,
    )
    .expect("reserve obligation");

    // Enable site telemetry ingest. First run 3 healthy batches of 2 samples each (total_offered=6 >
    // per-batch capacity=4, 0 drops): rho MUST reflect per-batch load (0.50, Nominal), NOT cumulative!
    let policy = IngestPolicy {
        site_id: "carlin-mill".to_string(),
        seal_interval_ns: 60_000_000_000,
        max_segment_samples: 100,
        max_segment_bytes: 64 * 1024,
        max_batch_admit_samples: 4,
        downsample_stride: 2,
        ring_capacity_samples: 16,
    };
    node.enable_telemetry_ingest(policy)
        .expect("enable telemetry ingest");
    for b in 0..3u64 {
        let healthy = vec![
            TelemetrySample {
                signal_id: 7,
                timestamp_ns: 100 + b * 100,
                value_scaled: 100 + b as i64,
                scale_exp10: -2,
                quality_flags: 0,
            },
            TelemetrySample {
                signal_id: 7,
                timestamp_ns: 110 + b * 100,
                value_scaled: 101 + b as i64,
                scale_exp10: -2,
                quality_flags: 0,
            },
        ];
        let _ = node
            .ingest_telemetry_batch(&healthy)
            .expect("ingest healthy batch");
    }
    let healthy_snap = snapshot_from_fmined_node(
        &node,
        None,
        vec![],
        None,
        vec![],
        vec![],
        2_800,
        60_000_000_000,
        Confidentiality::public(),
    )
    .expect("healthy multi-batch snapshot");
    assert_eq!(healthy_snap.ingest_sites.len(), 1);
    assert_eq!(healthy_snap.ingest_sites[0].total_offered, 6);
    assert_eq!(healthy_snap.ingest_sites[0].total_admitted, 6);
    assert_eq!(healthy_snap.ingest_sites[0].total_dropped, 0);
    assert_eq!(healthy_snap.ingest_sites[0].rho_bps, 5_000);
    assert_eq!(healthy_snap.ingest_sites[0].severity, Severity::Nominal);
    // An open OB-TARP obligation must elevate both ObligationQueueSummary and overall_severity to Critical.
    assert_eq!(healthy_snap.obligations.severity(), Severity::Critical);
    assert_eq!(healthy_snap.overall_severity(), Severity::Critical);
    let healthy_app = OpsApp::new(
        healthy_snap.clone(),
        Confidentiality::public(),
        120,
        24,
        RenderMode::PlainText,
    )
    .expect("healthy app");
    let healthy_frame = render_frame(&healthy_app).expect("render healthy overview");
    assert!(
        healthy_frame
            .plain_lines
            .iter()
            .any(|l| l.contains("[CRIT] 3. Obligations")),
        "Overview Panel 0 must show [CRIT] for open OB-TARP: {:?}",
        healthy_frame.plain_lines
    );

    // Now trigger deterministic overload backpressure (8 offered -> 4 admitted, 4 dropped, 1 receipt).
    let batch: Vec<TelemetrySample> = (0..8u64)
        .map(|i| TelemetrySample {
            signal_id: 7,
            timestamp_ns: 1_000 + i * 10,
            value_scaled: 100 + i as i64,
            scale_exp10: -2,
            quality_flags: 0,
        })
        .collect();
    let _ = node
        .ingest_telemetry_batch(&batch)
        .expect("ingest overloaded batch");

    // Direct in-process projection from live FminedNode includes both cells, live telemetry, & obligations.
    let snap = snapshot_from_fmined_node(
        &node,
        None,
        vec![],
        None,
        vec![],
        vec![],
        3_000,
        60_000_000_000,
        Confidentiality::public(),
    )
    .expect("snapshot from node");
    assert_eq!(snap.node_id, "node-site-carlin");
    assert_eq!(snap.mode, "running");
    assert_eq!(snap.sync_cells.len(), 2);
    assert_eq!(snap.sync_cells[0].local_seq, 2);
    assert_eq!(snap.ingest_sites.len(), 1);
    assert_eq!(snap.ingest_sites[0].site_id, "carlin-mill");
    assert_eq!(snap.ingest_sites[0].total_offered, 14);
    assert_eq!(snap.ingest_sites[0].total_admitted, 10);
    assert_eq!(snap.ingest_sites[0].total_dropped, 4);
    assert_eq!(snap.ingest_sites[0].receipt_count, 1);
    assert_eq!(snap.ingest_sites[0].capacity_samples, 4);
    assert_eq!(snap.ingest_sites[0].rho_bps, 20_000);
    assert_eq!(snap.ingest_sites[0].ring_retained, 14);
    assert_eq!(snap.ingest_sites[0].ring_capacity, 16);
    assert_eq!(
        snap.ingest_sites[0].last_drop_reason.as_deref(),
        Some("overload_downsampled")
    );
    assert_eq!(snap.ingest_sites[0].severity, Severity::Critical);
    assert_eq!(snap.obligations.total_open, 1);
    assert_eq!(snap.obligations.open_items.len(), 1);
    assert_eq!(snap.obligations.open_items[0].obligation_id, "OB-TARP-001");
    assert_eq!(snap.obligations.open_items[0].kind_code, "OB-TARP");
    assert_eq!(
        snap.obligations.open_items[0].owner_region,
        "CELL-SITE(carlin)"
    );
    assert_eq!(snap.obligations.open_items[0].severity, Severity::Critical);

    // Live Unix-socket polling against real FminedServer + live fmine-tui binary E2E.
    #[cfg(unix)]
    {
        use fmine_service::socket::{FminedClient, FminedServer};
        use fmine_tui::poll_fmined_socket;
        use std::sync::{Arc, Mutex};

        let shared = Arc::new(Mutex::new(node));
        let server = FminedServer::bind(Arc::clone(&shared)).expect("bind fmined.sock");
        let handle = std::thread::spawn(move || server.serve_until_shutdown());

        let live_snap = poll_fmined_socket(&sock_path, 4_000).expect("poll live fmined.sock");
        assert_eq!(live_snap.node_id, "node-site-carlin");
        assert_eq!(live_snap.role, "site");
        assert_eq!(live_snap.mode, "running");
        assert_eq!(live_snap.sync_cells.len(), 2);
        assert_eq!(live_snap.sync_cells[0].local_seq, 2);
        assert_eq!(live_snap.ingest_sites.len(), 1);
        assert_eq!(live_snap.ingest_sites[0].site_id, "carlin-mill");
        assert_eq!(live_snap.ingest_sites[0].total_offered, 14);
        assert_eq!(live_snap.ingest_sites[0].total_dropped, 4);
        assert_eq!(live_snap.ingest_sites[0].rho_bps, 20_000);
        assert_eq!(live_snap.ingest_sites[0].receipt_count, 1);
        assert_eq!(live_snap.obligations, snap.obligations);

        // Run the compiled fmine-tui binary directly against the live Unix socket (Panel 2 & 3 + `r` refresh).
        let bin = env!("CARGO_BIN_EXE_fmine-tui");
        let mut child = Command::new(bin)
            .arg("--socket")
            .arg(&sock_path)
            .args([
                "--plain", "--panel", "ingest", "--width", "180", "--height", "22",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn fmine-tui --socket");
        {
            let mut stdin = child.stdin.take().expect("stdin");
            stdin
                .write_all(b"4\nr\nq\n")
                .expect("drive live socket TUI");
        }
        let bin_out = child.wait_with_output().expect("wait fmine-tui --socket");
        assert!(
            bin_out.status.success(),
            "fmine-tui --socket failed: {}",
            String::from_utf8_lossy(&bin_out.stderr)
        );
        let bin_text = String::from_utf8(bin_out.stdout).expect("utf8");
        assert!(bin_text.contains("carlin-mill"), "{bin_text}");
        assert!(bin_text.contains("2.00"), "{bin_text}");
        assert!(bin_text.contains("OB-TARP-001"), "{bin_text}");
        assert!(bin_text.contains(TUI_NO_CLAIM), "{bin_text}");
        assert!(!bin_text.contains('\x1b'));

        // Follow-up healthy batch of 2 AND obligation resolution sent LIVE over fmined.sock IPC!
        let rec_ipc = FminedClient::send_request(
            &sock_path,
            r#"{"op":"ingest_telemetry","samples":[{"signal_id":7,"timestamp_ns":2000,"value_scaled":120,"scale_exp10":-2,"quality_flags":0},{"signal_id":7,"timestamp_ns":2010,"value_scaled":121,"scale_exp10":-2,"quality_flags":0}]}"#,
        )
        .expect("ingest recovery batch over IPC");
        assert!(rec_ipc.contains("\"ok\":true"), "{rec_ipc}");
        let rslv_ipc = FminedClient::send_request(
            &sock_path,
            r#"{"op":"resolve_obligation","cell_id":"CELL-SITE(carlin)","obligation_id":"OB-TARP-001","payload":"cleared"}"#,
        )
        .expect("resolve obligation over IPC");
        assert!(rslv_ipc.contains("\"ok\":true"), "{rslv_ipc}");
        let rec_snap = poll_fmined_socket(&sock_path, 5_000).expect("poll post-recovery socket");
        assert_eq!(rec_snap.ingest_sites[0].total_offered, 16);
        assert_eq!(rec_snap.ingest_sites[0].total_dropped, 4);
        assert_eq!(rec_snap.ingest_sites[0].rho_bps, 5_000);
        assert_eq!(rec_snap.ingest_sites[0].severity, Severity::Critical);
        assert_eq!(rec_snap.obligations.total_open, 0);
        assert_eq!(rec_snap.obligations.severity(), Severity::Nominal);

        // Escalate writer failure to force ReadOnlyDegraded mode (exit 4) and re-poll live socket!
        // Even though active leases are cleared in degraded mode, polling {"op":"version_vector"}
        // must keep both cells visible in Panel 1 with their authoritative ledger fencing epochs!
        {
            let mut guard = shared.lock().expect("lock node");
            let writer = Child::keyed(RegionKind::LedgerWriter, "CELL-SITE(carlin)");
            for t in 1..=6u64 {
                let _ = guard.report_failure(&writer, 10_000 + t * 1_000);
            }
        }
        let deg_snap = poll_fmined_socket(&sock_path, 20_000).expect("poll degraded fmined.sock");
        assert_eq!(deg_snap.mode, "read_only_degraded");
        assert_eq!(
            deg_snap.read_only_degraded_cell.as_deref(),
            Some("CELL-SITE(carlin)")
        );
        assert_eq!(deg_snap.overall_severity(), Severity::Critical);
        assert_eq!(
            deg_snap.sync_cells.len(),
            2,
            "unleased cells must stay visible via version_vector after degraded lease clearance"
        );
        let carlin = deg_snap
            .sync_cells
            .iter()
            .find(|c| c.cell_id == "CELL-SITE(carlin)")
            .expect("carlin cell present");
        assert_eq!(carlin.epoch, 1);
        assert_eq!(carlin.local_seq, 3);
        assert_eq!(carlin.status_label, "read_only_degraded");
        assert_eq!(carlin.severity, Severity::Critical);
        let cortez = deg_snap
            .sync_cells
            .iter()
            .find(|c| c.cell_id == "CELL-SITE(cortez)")
            .expect("cortez cell present");
        assert_eq!(cortez.status_label, "replica_tracked");
        assert_eq!(cortez.severity, Severity::Critical);
        // Verify direct in-process snapshot matches live socket sync_cells AND obligations on degraded node.
        let inproc_deg = {
            let guard = shared.lock().expect("lock node");
            snapshot_from_fmined_node(
                &guard,
                None,
                vec![],
                None,
                vec![],
                vec![],
                20_000,
                60_000_000_000,
                Confidentiality::public(),
            )
            .expect("in-process degraded snapshot")
        };
        assert_eq!(inproc_deg.sync_cells, deg_snap.sync_cells);
        assert_eq!(inproc_deg.obligations, deg_snap.obligations);
        assert_eq!(deg_snap.ingest_sites.len(), 1);

        FminedClient::send_request(&sock_path, "{\"op\":\"shutdown\"}")
            .expect("send shutdown through live socket");
        let srv_res = handle.join().expect("join fmined server thread");
        assert!(srv_res.is_ok());
        assert!(!sock_path.exists(), "daemon removed its socket on shutdown");
    }
}

#[test]
fn test_fmine_tui_binary_check_gate_demo_once_and_interactive_stdin() {
    let root = workspace_root();
    let bin = env!("CARGO_BIN_EXE_fmine-tui");

    // 1. --check-gate exits 0 and emits honest INT-FTUI-001-STD-FALLBACK JSON (never bare INT-FTUI-001
    //    while frankentui is absent from Cargo.lock; NB-19.2 / Plan §34.2).
    let gate_out = Command::new(bin)
        .arg("--workspace")
        .arg(&root)
        .arg("--check-gate")
        .output()
        .expect("run fmine-tui --check-gate");
    assert!(
        gate_out.status.success(),
        "fmine-tui --check-gate failed: {}",
        String::from_utf8_lossy(&gate_out.stderr)
    );
    let gate_stdout = String::from_utf8(gate_out.stdout).expect("utf8");
    assert!(
        gate_stdout.contains("\"gate\":\"INT-FTUI-001-STD-FALLBACK\""),
        "{gate_stdout}"
    );
    assert!(
        !gate_stdout.contains("\"gate\":\"INT-FTUI-001\""),
        "fallback binary must never claim bare INT-FTUI-001 pass: {gate_stdout}"
    );
    assert!(
        gate_stdout.contains("\"frankentui_linked\":false"),
        "{gate_stdout}"
    );
    assert!(
        gate_stdout.contains("\"mode\":\"std_inline_fallback\""),
        "{gate_stdout}"
    );
    assert!(gate_stdout.contains("\"passed\":true"), "{gate_stdout}");

    // 2. --demo --once renders inline ANSI frame with permanent INV-002 footer and zero alt-screen.
    let once_out = Command::new(bin)
        .args([
            "--demo", "--once", "--panel", "ingest", "--width", "180", "--height", "20",
        ])
        .output()
        .expect("run fmine-tui --demo --once");
    assert!(once_out.status.success());
    let once_stdout = String::from_utf8(once_out.stdout).expect("utf8");
    assert!(once_stdout.contains("SYNTHETIC DEMO"));
    assert!(once_stdout.contains("cortez-mill"));
    assert!(once_stdout.contains(TUI_NO_CLAIM));
    for seq in FORBIDDEN_ALT_SCREEN_SEQUENCES {
        assert!(!once_stdout.contains(seq));
    }

    // 3. Interactive inline stdin loop honors Tab (`\t`), Space (` `), numeric panels, and quits on `q`.
    let mut child = Command::new(bin)
        .args(["--demo", "--plain", "--width", "120", "--height", "18"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn interactive fmine-tui");
    {
        let mut stdin = child.stdin.take().expect("stdin");
        stdin
            .write_all(b"\t\n \n5\n6\nj\nq\n")
            .expect("write interactive commands");
    }
    let out = child.wait_with_output().expect("wait interactive");
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).expect("utf8");
    // Tab from Overview -> SyncLag shows CELL-SITE(carlin); 5 -> PostingSlots; 6 -> Refusals.
    assert!(text.contains("CELL-SITE(carlin)"));
    assert!(text.contains("SLOT-CARLIN-001"));
    assert!(text.contains("FMINE-REF-501"));
    assert!(!text.contains('\x1b'));

    // 4. Interactive `r` refresh refusal stays alive and surfaces FMINE-REF-207 in Panel 5 (Refusals).
    let status_dir =
        std::env::temp_dir().join(format!("fmine_tui_refresh_refusal_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&status_dir);
    let status_file = status_dir.join("status.json");
    let valid_status = r#"{"ok":true,"exit_code":0,"status":{"schema":"fmine.fmined.status.v1","node_id":"n-ref","role":"site","mode":"running","read_only_cell":null,"restarts_total":0,"running_regions":[],"stale_peers":[],"leases":[],"telemetry":{"enabled":false},"open_obligations_count":0,"open_obligations":[],"flags":{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false}}}"#;
    std::fs::write(&status_file, valid_status).expect("write initial status file");
    let mut child2 = Command::new(bin)
        .arg("--status-file")
        .arg(&status_file)
        .args(["--plain", "--width", "180", "--height", "22"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn status-file fmine-tui");
    {
        use std::io::BufRead as _;
        let mut reader = std::io::BufReader::new(child2.stdout.take().expect("stdout"));
        let mut first_frame = String::new();
        // Wait for the initial frame footer before mutating status.json (100% deterministic).
        loop {
            let mut line = String::new();
            let n = reader
                .read_line(&mut line)
                .expect("read initial frame line");
            assert!(n > 0, "unexpected EOF waiting for initial frame");
            first_frame.push_str(&line);
            if line.contains("INV-002") || line.contains(TUI_NO_CLAIM) {
                break;
            }
        }
        assert!(first_frame.contains("node=n-ref"), "{first_frame}");
        std::fs::write(
            &status_file,
            r#"{"ok":false,"exit_code":3,"error":"simulated refresh fault"}"#,
        )
        .expect("overwrite status with refusal");
        {
            let mut stdin = child2.stdin.take().expect("stdin2");
            stdin.write_all(b"r\nq\n").expect("send r then q");
        }
        let mut rest = String::new();
        std::io::Read::read_to_string(&mut reader, &mut rest).expect("read remaining stdout");
        let st = child2.wait().expect("wait child2");
        assert!(st.success(), "fmine-tui must stay alive on refresh refusal");
        assert!(rest.contains("[6:Refusals]"), "{rest}");
        assert!(rest.contains("FMINE-REF-207"), "{rest}");
        assert!(rest.contains("simulated refresh fault"), "{rest}");
    }
    let _ = std::fs::remove_dir_all(&status_dir);
}

#[test]
fn test_fresh_eyes_hardening_po_bed_7_strict_json_dcs_sanitization_and_strict_verbs_gate() {
    let now_ns = 1_780_000_000_000_000_000;

    // 1. PO-BED-7: offered > capacity without ContinuityReceipts MUST refuse with FMINE-REF-101.
    let err = IngestSiteRow::from_receipts("site-overload", 100, 150, &[], 100, 200)
        .expect_err("silent drop without ContinuityReceipt refused");
    assert_eq!(err.code, RefusalCode::Conservation101.as_str());

    // 2. ring_retained > ring_capacity MUST refuse with FMINE-REF-109.
    let err_ring = IngestSiteRow::from_receipts("site-ok", 100, 80, &[], 201, 200)
        .expect_err("ring_retained > ring_capacity refused");
    assert_eq!(
        err_ring.code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    // 3. Malformed leases / running_regions JSON types MUST fail closed instead of being ignored.
    let bad_leases = r#"{"ok":true,"exit_code":0,"status":{"schema":"fmine.fmined.status.v1","node_id":"n1","role":"site","mode":"running","read_only_cell":null,"restarts_total":0,"running_regions":[],"stale_peers":[],"leases":123,"open_obligations_count":0,"flags":{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false}}}"#;
    assert_eq!(
        parse_fmined_status_json(bad_leases, now_ns)
            .expect_err("non-array leases refused")
            .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );
    let bad_regions = r#"{"ok":true,"exit_code":0,"status":{"schema":"fmine.fmined.status.v1","node_id":"n1","role":"site","mode":"running","read_only_cell":null,"restarts_total":0,"running_regions":[42],"stale_peers":[],"leases":[],"open_obligations_count":0,"flags":{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false}}}"#;
    assert_eq!(
        parse_fmined_status_json(bad_regions, now_ns)
            .expect_err("non-string running_regions item refused")
            .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    // 4. DCS/APC/PM string escape sequences are stripped completely by sanitize_terminal_text.
    assert_eq!(
        sanitize_terminal_text("ok\x1bP+q544e\x1b\\_clean\x1b_Ga=T\x1b\\!"),
        "ok_clean!"
    );

    // 5. Strict verbs.toml gate parser rejects duplicate verb paths and missing schema_version.
    let snap = demo_synthetic_snapshot(now_ns).expect("demo");
    let dup_verbs = b"schema_version = 1\n[[verb]]\npath = \"doctor\"\nmutates_authority = false\n[[verb]]\npath = \"doctor\"\nmutates_authority = true\n";
    let dup_rep = verify_int_ftui_001(dup_verbs, &["doctor"], &snap);
    assert!(!dup_rep.passed);
    assert!(
        dup_rep
            .violations
            .iter()
            .any(|v| v.detail.contains("duplicate [[verb]]"))
    );

    let no_ver = b"[[verb]]\npath = \"doctor\"\nmutates_authority = false\n";
    let no_ver_rep = verify_int_ftui_001(no_ver, &["doctor"], &snap);
    assert!(!no_ver_rep.passed);
    assert!(
        no_ver_rep
            .violations
            .iter()
            .any(|v| v.detail.contains("schema_version = 1"))
    );

    // 6. Live telemetry conservation & silent-drop guards (PO-BED-7) and version_vector IPC errors.
    let silent_drop = r#"{"ok":true,"exit_code":0,"status":{"schema":"fmine.fmined.status.v1","node_id":"n1","role":"site","mode":"running","read_only_cell":null,"restarts_total":0,"running_regions":[],"stale_peers":[],"leases":[],"telemetry":{"enabled":true,"site_id":"s1","capacity_samples":4,"total_offered":8,"total_admitted":4,"total_dropped":4,"continuity_receipts":0,"raw_ring_len":8,"raw_ring_capacity":16},"open_obligations_count":0,"flags":{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false}}}"#;
    assert_eq!(
        parse_fmined_status_json(silent_drop, now_ns)
            .expect_err("silent drop refused")
            .code,
        RefusalCode::Conservation101.as_str()
    );
    let non_conserving = r#"{"ok":true,"exit_code":0,"status":{"schema":"fmine.fmined.status.v1","node_id":"n1","role":"site","mode":"running","read_only_cell":null,"restarts_total":0,"running_regions":[],"stale_peers":[],"leases":[],"telemetry":{"enabled":true,"site_id":"s1","capacity_samples":4,"total_offered":10,"total_admitted":4,"total_dropped":4,"continuity_receipts":1,"raw_ring_len":8,"raw_ring_capacity":16},"open_obligations_count":0,"flags":{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false}}}"#;
    assert_eq!(
        parse_fmined_status_json(non_conserving, now_ns)
            .expect_err("non-conserving telemetry refused")
            .code,
        RefusalCode::Conservation101.as_str()
    );
    let ok_status = r#"{"ok":true,"exit_code":0,"status":{"schema":"fmine.fmined.status.v1","node_id":"n1","role":"site","mode":"running","read_only_cell":null,"restarts_total":0,"running_regions":[],"stale_peers":[],"leases":[],"telemetry":{"enabled":false},"open_obligations_count":0,"flags":{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false}}}"#;
    let vv_err = r#"{"ok":false,"exit_code":3,"code":"FMINE-REF-207","error":"cap exceeded"}"#;
    assert_eq!(
        parse_fmined_live_ipc_json(ok_status, Some(vv_err), now_ns)
            .expect_err("version_vector ok=false refused")
            .code,
        RefusalCode::NumericalCertificateFailed207.as_str()
    );
    let vv_missing_body = r#"{"ok":true,"exit_code":0}"#;
    assert_eq!(
        parse_fmined_live_ipc_json(ok_status, Some(vv_missing_body), now_ns)
            .expect_err("version_vector missing body refused")
            .code,
        RefusalCode::NumericalCertificateFailed207.as_str()
    );

    // 7. Fresh-eyes fail-closed IPC regressions: missing required fields, batch>total, count mismatch,
    // null status wrapper, and monotonic version-vector merge (never regresses seq or clobbers mmr).
    assert_eq!(
        parse_fmined_status_json(r#"{"ok":true,"exit_code":0,"status":null}"#, now_ns)
            .expect_err("null status in wrapper refused")
            .code,
        RefusalCode::NumericalCertificateFailed207.as_str()
    );
    let empty_tel = r#"{"ok":true,"exit_code":0,"status":{"schema":"fmine.fmined.status.v1","node_id":"n1","role":"site","mode":"running","read_only_cell":null,"restarts_total":0,"running_regions":[],"stale_peers":[],"leases":[],"telemetry":{},"open_obligations_count":0,"flags":{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false}}}"#;
    assert_eq!(
        parse_fmined_status_json(empty_tel, now_ns)
            .expect_err("telemetry missing enabled refused")
            .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );
    let trunc_tel = r#"{"ok":true,"exit_code":0,"status":{"schema":"fmine.fmined.status.v1","node_id":"n1","role":"site","mode":"running","read_only_cell":null,"restarts_total":0,"running_regions":[],"stale_peers":[],"leases":[],"telemetry":{"enabled":true,"site_id":"s1","capacity_samples":4,"total_offered":4,"total_admitted":4},"open_obligations_count":0,"flags":{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false}}}"#;
    assert_eq!(
        parse_fmined_status_json(trunc_tel, now_ns)
            .expect_err("truncated telemetry counters refused")
            .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );
    let batch_gt_total = r#"{"ok":true,"exit_code":0,"status":{"schema":"fmine.fmined.status.v1","node_id":"n1","role":"site","mode":"running","read_only_cell":null,"restarts_total":0,"running_regions":[],"stale_peers":[],"leases":[],"telemetry":{"enabled":true,"site_id":"s1","capacity_samples":4,"last_batch_offered":6,"total_offered":4,"total_admitted":4,"total_dropped":0,"continuity_receipts":0,"raw_ring_len":4,"raw_ring_capacity":16},"open_obligations_count":0,"flags":{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false}}}"#;
    assert_eq!(
        parse_fmined_status_json(batch_gt_total, now_ns)
            .expect_err("last_batch_offered > total_offered refused")
            .code,
        RefusalCode::Conservation101.as_str()
    );
    let missing_lease_epoch = r#"{"ok":true,"exit_code":0,"status":{"schema":"fmine.fmined.status.v1","node_id":"n1","role":"site","mode":"running","read_only_cell":null,"restarts_total":0,"running_regions":[],"stale_peers":[],"leases":[{"cell_id":"C1","committed_count":1}],"open_obligations_count":0,"flags":{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false}}}"#;
    assert_eq!(
        parse_fmined_status_json(missing_lease_epoch, now_ns)
            .expect_err("missing lease epoch refused")
            .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );
    let missing_vv_seq =
        r#"{"ok":true,"exit_code":0,"version_vector":{"cells":[{"cell_id":"C1","epoch":1}]}}"#;
    assert_eq!(
        parse_fmined_live_ipc_json(ok_status, Some(missing_vv_seq), now_ns)
            .expect_err("missing version_vector commit_seq refused")
            .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );
    let ob_count_mismatch = r#"{"ok":true,"exit_code":0,"status":{"schema":"fmine.fmined.status.v1","node_id":"n1","role":"site","mode":"running","read_only_cell":null,"restarts_total":0,"running_regions":[],"stale_peers":[],"leases":[],"open_obligations_count":2,"open_obligations":[{"cell_id":"C1","obligation_id":"OB-TARP-1"}],"flags":{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false}}}"#;
    assert_eq!(
        parse_fmined_status_json(ob_count_mismatch, now_ns)
            .expect_err("open_obligations_count mismatch refused")
            .code,
        RefusalCode::Conservation101.as_str()
    );
    // Stale version_vector never regresses local_seq or clobbers valid lease mmr_root with "-".
    let leased_status = r#"{"ok":true,"exit_code":0,"status":{"schema":"fmine.fmined.status.v1","node_id":"n1","role":"site","mode":"running","read_only_cell":null,"restarts_total":0,"running_regions":[],"stale_peers":[],"leases":[{"cell_id":"C1","epoch":2,"holder_id":"n1","committed_count":5,"mmr_root":"abcdef1234567890"}],"open_obligations_count":0,"flags":{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false}}}"#;
    let stale_vv = r#"{"ok":true,"exit_code":0,"version_vector":{"cells":[{"cell_id":"C1","epoch":1,"commit_seq":3,"mmr_root":""}]}}"#;
    let merged = parse_fmined_live_ipc_json(leased_status, Some(stale_vv), now_ns)
        .expect("monotonic merge succeeds");
    assert_eq!(merged.sync_cells[0].epoch, 2);
    assert_eq!(merged.sync_cells[0].local_seq, 5);
    assert_eq!(merged.sync_cells[0].mmr_root_short, "abcdef123456");

    // 8. Fresh-eyes regressions:
    // (a) Legacy telemetry omitting last_batch_offered with cumulative total_offered > capacity
    //     and zero drops refuses honestly with 109 (cannot compute per-batch rho), not false 101.
    let legacy_multi_batch = r#"{"ok":true,"exit_code":0,"status":{"schema":"fmine.fmined.status.v1","node_id":"n1","role":"site","mode":"running","read_only_cell":null,"restarts_total":0,"running_regions":[],"stale_peers":[],"leases":[],"telemetry":{"enabled":true,"site_id":"s1","capacity_samples":8,"total_offered":12,"total_admitted":12,"total_dropped":0,"continuity_receipts":0,"raw_ring_len":12,"raw_ring_capacity":16},"open_obligations_count":0,"flags":{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false}}}"#;
    assert_eq!(
        parse_fmined_status_json(legacy_multi_batch, now_ns)
            .expect_err("legacy multi-batch without last_batch_offered must refuse with 109")
            .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );
    // (b) Omitted open_obligations_count with non-empty open_obligations parses cleanly and surfaces
    //     OB-TARP Critical, while explicit null open_obligations_count is refused with 109.
    let omitted_ob_cnt = r#"{"ok":true,"exit_code":0,"status":{"schema":"fmine.fmined.status.v1","node_id":"n1","role":"site","mode":"running","read_only_cell":null,"restarts_total":0,"running_regions":[],"stale_peers":[],"leases":[],"open_obligations":[{"cell_id":"C1","obligation_id":"OB-TARP-1"}],"flags":{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false}}}"#;
    let parsed_omitted_cnt = parse_fmined_status_json(omitted_ob_cnt, now_ns)
        .expect("omitted count + open_obligations ok");
    assert_eq!(parsed_omitted_cnt.obligations.total_open, 1);
    assert_eq!(
        parsed_omitted_cnt.obligations.severity(),
        Severity::Critical
    );
    assert_eq!(parsed_omitted_cnt.overall_severity(), Severity::Critical);
    let null_ob_cnt = r#"{"ok":true,"exit_code":0,"status":{"schema":"fmine.fmined.status.v1","node_id":"n1","role":"site","mode":"running","read_only_cell":null,"restarts_total":0,"running_regions":[],"stale_peers":[],"leases":[],"open_obligations_count":null,"open_obligations":[{"cell_id":"C1","obligation_id":"OB-TARP-1"}],"flags":{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false}}}"#;
    assert_eq!(
        parse_fmined_status_json(null_ob_cnt, now_ns)
            .expect_err("null open_obligations_count refused with 109")
            .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );
}
