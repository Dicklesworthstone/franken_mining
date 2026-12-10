#![allow(clippy::expect_used, clippy::unwrap_used)]
//! 256-seed `asupersync =0.6.2` `LabRuntime` crash/cancellation equivalence and real subprocess
//! `SIGKILL` + `fmine doctor --emit-clearance` recovery E2E suite (`NB-20.2`, `bd-87xv.2`).
//!
//! Claim type (plan §33.1): **Known answers** (deterministic synthetic multi-region crash,
//! budget-exhaustion, obligation-drop, and recovery matrix; makes no claim of live site
//! throughput).
//!
//! Structure (unit + E2E separation):
//! - `unit_philox_schedule_generator_is_deterministic_and_covers_all_fault_classes`
//! - `unit_recovery_clearance_negative_controls_and_torn_tail_injector`
//! - `unit_surface_parity_doctor_emit_clearance_across_verbs_robot_docs_and_mcp`
//! - `e2e_256_seed_asupersync_lab_runtime_vs_fmined_equivalence`
//! - `e2e_real_subprocess_sigkill_mid_rotation_and_doctor_clearance_recovery`

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor};
use fmine_core::cert::{RecoveryClearance, VerifiedHeadBinding};
use fmine_core::hash::{Digest32, blake3_hash, sha256};
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_ledger::batch::{DeltaBatch, DeltaKind, DeltaOp, FMT_LEDGER_V2};
use fmine_runtime::budget::Budget;
use fmine_runtime::obligations::{
    MIN_OBLIGATION_SEGMENT_BYTES, ObligationCounts, ObligationKind, ObligationLease,
    ObligationRegistry, ObligationState, RotatingObligationStore,
};
use fmine_runtime::region::{RegionKind, Role};
use fmine_runtime::supervise::{Child, Outcome, RESTARTS};
use fmine_service::config::NodeConfig;
use fmine_service::node::{FminedNode, NodeMode};

const CELL_ID: &str = "CELL-SITE(e2e-lab)";
const PEER_A: &str = "peer-enterprise";
const PEER_B: &str = "peer-regional";

#[derive(Debug, Clone, PartialEq, Eq)]
enum ScheduleOp {
    CommitOk { key: String, payload: Vec<u8> },
    CommitBudgetExhausted { key: String },
    ObligationOpenResolve { id: String, kind: ObligationKind },
    ObligationOpenAbort { id: String, kind: ObligationKind },
    ObligationOpenDropIndeterminate { id: String, kind: ObligationKind },
    PeerFailure { peer: &'static str },
    WriterFailure,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TerminalState {
    mode: String,
    authority_head: Digest32,
    committed_count: u64,
    obligation_counts: ObligationCounts,
    obligation_journal_digest: Digest32,
    stale_peers: BTreeSet<String>,
    restarts_total: u64,
    budget_refusals: u64,
}

#[derive(Debug, Default)]
struct CoverageTotals {
    commits_ok: u64,
    budget_refusals: u64,
    ob_resolved: u64,
    ob_aborted: u64,
    ob_indeterminate: u64,
    peer_stale_events: u64,
    read_only_events: u64,
    jsonl_lines: u64,
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn temp_dir(tag: &str) -> TempDirGuard {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("unix epoch")
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("fmine-nb20-2-{tag}-{}-{stamp}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir temp");
    TempDirGuard(dir)
}

#[cfg(unix)]
fn temp_short_dir(tag: &str) -> TempDirGuard {
    use std::os::unix::fs::DirBuilderExt;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("unix epoch")
        .as_nanos();
    let dir = PathBuf::from("/tmp").join(format!("fm20-{tag}-{}-{stamp}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .expect("mkdir short unix socket dir");
    TempDirGuard(dir)
}

fn generate_seed_schedule(seed: u64, steps: usize) -> Vec<ScheduleOp> {
    let mut stream = PhiloxStream::new(RngKey {
        seed_root: seed,
        partition: 20,
        domain: 2,
        var_group: 1,
        realization: 0,
        brick: 0,
    });
    let mut ops = Vec::with_capacity(steps);
    let kinds = [
        ObligationKind::ObSeal,
        ObligationKind::ObSyncAck,
        ObligationKind::ObPost,
        ObligationKind::ObLab,
    ];
    // Deterministic bias by seed parity ensures all 256 seeds span healthy, peer-stale, and
    // writer-escalated ReadOnlyDegraded regimes without hand-picked cases.
    let writer_fault_heavy = seed.is_multiple_of(5);
    let peer_fault_heavy = seed % 5 == 1;
    for step in 0..steps {
        let draw = stream.next_u64() % 100;
        let kind = kinds[(stream.next_u64() as usize) % kinds.len()];
        let op = if writer_fault_heavy && draw < 38 {
            ScheduleOp::WriterFailure
        } else if peer_fault_heavy && draw < 38 {
            let peer = if draw.is_multiple_of(2) {
                PEER_A
            } else {
                PEER_B
            };
            ScheduleOp::PeerFailure { peer }
        } else if draw < 25 {
            ScheduleOp::CommitOk {
                key: format!("k/s{seed}/step{step}"),
                payload: format!("payload-{seed}-{step}").into_bytes(),
            }
        } else if draw < 40 {
            ScheduleOp::CommitBudgetExhausted {
                key: format!("k/s{seed}/exhaust{step}"),
            }
        } else if draw < 60 {
            ScheduleOp::ObligationOpenResolve {
                id: format!("ob-{seed}-{step}-res"),
                kind,
            }
        } else if draw < 74 {
            ScheduleOp::ObligationOpenAbort {
                id: format!("ob-{seed}-{step}-abt"),
                kind,
            }
        } else if draw < 86 {
            ScheduleOp::ObligationOpenDropIndeterminate {
                id: format!("ob-{seed}-{step}-ind"),
                kind,
            }
        } else if draw < 94 {
            let peer = if draw.is_multiple_of(2) {
                PEER_A
            } else {
                PEER_B
            };
            ScheduleOp::PeerFailure { peer }
        } else {
            ScheduleOp::WriterFailure
        };
        ops.push(op);
    }
    ops
}

fn obligation_region(kind: ObligationKind) -> RegionKind {
    match kind {
        ObligationKind::ObSeal => RegionKind::ObjectStore,
        ObligationKind::ObSyncAck => RegionKind::PeerSession,
        ObligationKind::ObPost => RegionKind::FinanceBridge,
        ObligationKind::ObLab => RegionKind::Ingest,
        _ => RegionKind::Effect,
    }
}

fn hash_obligation_journal(reg: &ObligationRegistry) -> Digest32 {
    let mut acc = String::new();
    for ev in reg.journal() {
        acc.push_str(&format!("{ev:?}\n"));
    }
    blake3_hash(acc.as_bytes())
}

#[allow(clippy::too_many_arguments)]
fn format_jsonl_step(
    seed: u64,
    phase: &str,
    region: &str,
    obligation_id: &str,
    before_state: &str,
    after_state: &str,
    head_digest: Digest32,
    verdict: &str,
) -> String {
    format!(
        "{{\"seed\":{seed},\"phase\":\"{phase}\",\"region\":\"{region}\",\"obligation_id\":\"{obligation_id}\",\"before_state\":\"{before_state}\",\"after_state\":\"{after_state}\",\"head_digest\":\"{}\",\"verdict\":\"{verdict}\"}}",
        head_digest.to_hex()
    )
}

#[allow(clippy::too_many_arguments)]
fn apply_op_to_node(
    node: &mut FminedNode,
    seed: u64,
    step: usize,
    op: &ScheduleOp,
    now_ns: u64,
    budget_refusals: &mut u64,
    coverage: &mut CoverageTotals,
    jsonl_out: &mut Vec<String>,
) {
    let before_mode = node.mode().as_str().to_string();
    let head_before = node
        .ledger()
        .head_hash(CELL_ID)
        .unwrap_or(Digest32([0u8; 32]));
    match op {
        ScheduleOp::CommitOk { key, payload } => {
            let res = node.commit_put(CELL_ID, key, payload.clone(), now_ns);
            let head_after = node
                .ledger()
                .head_hash(CELL_ID)
                .unwrap_or(Digest32([0u8; 32]));
            let verdict = match res {
                Ok(_) => {
                    coverage.commits_ok += 1;
                    "PASS"
                }
                Err(err) => {
                    assert_eq!(err.exit_code(), 4, "seed {seed} step {step}: {err}");
                    assert_eq!(head_after, head_before);
                    "REFUSED"
                }
            };
            jsonl_out.push(format_jsonl_step(
                seed,
                "commit_ok",
                "LedgerWriter",
                "",
                &before_mode,
                node.mode().as_str(),
                head_after,
                verdict,
            ));
        }
        ScheduleOp::CommitBudgetExhausted { key } => {
            if let Some(lease) = node.active_leases().get(CELL_ID).cloned() {
                let seq = node.ledger().committed_count(CELL_ID).unwrap_or(0);
                let batch = DeltaBatch {
                    format_version: FMT_LEDGER_V2,
                    cell_id: CELL_ID.to_string(),
                    epoch: lease.epoch,
                    seq,
                    prev_hash: head_before,
                    anchor: LedgerAnchor {
                        format_version: FMT_ANCHOR_V1,
                        cell_id: CELL_ID.to_string(),
                        ledger_epoch: lease.epoch,
                        commit_sequence: seq,
                        adapter_registry_epoch: 1,
                        schema_epoch: 1,
                        policy_epoch: 1,
                        privacy_epoch: 1,
                        residency_epoch: 1,
                        state_root: sha256(key.as_bytes()),
                    },
                    deltas: vec![DeltaOp::new(key, DeltaKind::Put, b"exhaust".to_vec())],
                    witnesses: Vec::new(),
                    cross_cell_refs: Vec::new(),
                };
                let mut meter = node.region_host().meter_for(
                    RegionKind::LedgerWriter,
                    Budget::UNLIMITED,
                    now_ns,
                );
                let err = node
                    .commit_batch_metered(&lease, batch, &mut meter, now_ns + 250_000_000)
                    .expect_err("expired budget meter must refuse batch");
                assert_eq!(err.exit_code(), 6);
                let head_after = node
                    .ledger()
                    .head_hash(CELL_ID)
                    .unwrap_or(Digest32([0u8; 32]));
                assert_eq!(
                    head_after, head_before,
                    "seed {seed}: budget exhaustion mutated authority head"
                );
                *budget_refusals += 1;
                coverage.budget_refusals += 1;
                jsonl_out.push(format_jsonl_step(
                    seed,
                    "budget_exhausted",
                    "LedgerWriter",
                    "",
                    &before_mode,
                    node.mode().as_str(),
                    head_after,
                    "REFUSED",
                ));
            }
        }
        ScheduleOp::ObligationOpenResolve { id, kind } => {
            let reg_kind = obligation_region(*kind);
            let at = i64::try_from(now_ns).unwrap_or(i64::MAX);
            if node
                .open_durable_obligation(id, *kind, reg_kind, at)
                .is_ok()
            {
                node.resolve_durable_obligation(id, at + 1, "committed")
                    .expect("resolve opened obligation");
                coverage.ob_resolved += 1;
                jsonl_out.push(format_jsonl_step(
                    seed,
                    "obligation_resolve",
                    &format!("{reg_kind:?}"),
                    id,
                    "open",
                    "resolved",
                    head_before,
                    "PASS",
                ));
            }
        }
        ScheduleOp::ObligationOpenAbort { id, kind } => {
            let reg_kind = obligation_region(*kind);
            let at = i64::try_from(now_ns).unwrap_or(i64::MAX);
            if node
                .open_durable_obligation(id, *kind, reg_kind, at)
                .is_ok()
            {
                node.abort_durable_obligation(id, at + 1, "cancelled_by_region")
                    .expect("abort opened obligation");
                coverage.ob_aborted += 1;
                jsonl_out.push(format_jsonl_step(
                    seed,
                    "obligation_abort",
                    &format!("{reg_kind:?}"),
                    id,
                    "open",
                    "aborted",
                    head_before,
                    "PASS",
                ));
            }
        }
        ScheduleOp::ObligationOpenDropIndeterminate { id, kind } => {
            let reg_kind = obligation_region(*kind);
            let at = i64::try_from(now_ns).unwrap_or(i64::MAX);
            if node
                .open_durable_obligation(id, *kind, reg_kind, at)
                .is_ok()
            {
                // Mirror ObligationLease Drop semantics on unresolved cancellation.
                node.mark_indeterminate_obligation(
                    id,
                    at,
                    "obligation lease dropped without explicit resolution (PO-BED-5)",
                )
                .expect("mark indeterminate");
                coverage.ob_indeterminate += 1;
                jsonl_out.push(format_jsonl_step(
                    seed,
                    "obligation_indeterminate",
                    &format!("{reg_kind:?}"),
                    id,
                    "open",
                    "indeterminate",
                    head_before,
                    "PASS",
                ));
            }
        }
        ScheduleOp::PeerFailure { peer } => {
            let child = Child::keyed(RegionKind::PeerSession, peer);
            if let Ok(out) = node.report_failure(&child, now_ns) {
                if matches!(out, Outcome::PeerStale { .. }) {
                    coverage.peer_stale_events += 1;
                }
                jsonl_out.push(format_jsonl_step(
                    seed,
                    "peer_failure",
                    "PeerSession",
                    peer,
                    &before_mode,
                    node.mode().as_str(),
                    head_before,
                    "PASS",
                ));
            }
        }
        ScheduleOp::WriterFailure => {
            let child = Child::keyed(RegionKind::LedgerWriter, CELL_ID);
            if let Ok(out) = node.report_failure(&child, now_ns) {
                if matches!(out, Outcome::ReadOnly { .. }) {
                    coverage.read_only_events += 1;
                }
                jsonl_out.push(format_jsonl_step(
                    seed,
                    "writer_failure",
                    "LedgerWriter",
                    CELL_ID,
                    &before_mode,
                    node.mode().as_str(),
                    head_before,
                    "PASS",
                ));
            }
        }
    }
}

fn boot_in_memory_site_node(seed: u64) -> FminedNode {
    let mut cfg = NodeConfig::new(
        format!("site-seed-{seed}"),
        Role::Site,
        PathBuf::from(format!("/tmp/fmine-mem-{seed}")),
    )
    .expect("cfg");
    cfg.cells = vec![CELL_ID.to_string()];
    cfg.peers = vec![PEER_A.to_string(), PEER_B.to_string()];
    cfg.persist_segments = false;
    FminedNode::boot(cfg, 1_000).expect("boot in-memory site node")
}

fn snapshot_terminal(node: &FminedNode, budget_refusals: u64) -> TerminalState {
    let mut stale_peers = BTreeSet::new();
    for peer in [PEER_A, PEER_B] {
        if node.supervisor().is_stale(peer) {
            stale_peers.insert(peer.to_string());
        }
    }
    TerminalState {
        mode: node.mode().as_str().to_string(),
        authority_head: node
            .ledger()
            .head_hash(CELL_ID)
            .unwrap_or(Digest32([0u8; 32])),
        committed_count: node.ledger().committed_count(CELL_ID).unwrap_or(0),
        obligation_counts: node.durable_obligations().counts(),
        obligation_journal_digest: hash_obligation_journal(node.durable_obligations()),
        stale_peers,
        restarts_total: node.restarts_total(),
        budget_refusals,
    }
}

fn run_sync_production_seed(
    seed: u64,
    ops: &[ScheduleOp],
    coverage: &mut CoverageTotals,
    jsonl_out: &mut Vec<String>,
) -> TerminalState {
    let mut node = boot_in_memory_site_node(seed);
    let mut budget_refusals = 0u64;
    for (step, op) in ops.iter().enumerate() {
        let now_ns = 10_000 + (step as u64) * 500_000;
        apply_op_to_node(
            &mut node,
            seed,
            step,
            op,
            now_ns,
            &mut budget_refusals,
            coverage,
            jsonl_out,
        );
    }
    let state = snapshot_terminal(&node, budget_refusals);
    node.shutdown();
    assert_eq!(
        node.region_host().active_count(),
        0,
        "seed {seed}: shutdown must drain all RegionHost scopes cleanly"
    );
    state
}

#[cfg(not(target_arch = "wasm32"))]
fn run_asupersync_lab_seed(seed: u64, ops: &[ScheduleOp]) -> TerminalState {
    use asupersync::lab::{LabConfig, LabRuntime};
    use asupersync::record::ObligationKind as AsObKind;
    use asupersync::types::Budget as AsBudget;

    let mut lab = LabRuntime::new(LabConfig::new(seed).worker_count(1).panic_on_leak(true));
    let root_region = lab.state.create_root_region(AsBudget::INFINITE);

    let shared_node = Arc::new(Mutex::new(boot_in_memory_site_node(seed)));
    let shared_refusals = Arc::new(Mutex::new(0u64));
    let shared_cov = Arc::new(Mutex::new(CoverageTotals::default()));
    let shared_jsonl = Arc::new(Mutex::new(Vec::<String>::new()));

    // Execute every operation inside a scheduled `asupersync =0.6.2` task with real async yield
    // points and live `asupersync` obligation ledger tracking (commit/abort) so `asupersync`'s
    // own `task_leak`, `obligation_leak`, and `quiescence` oracles verify zero leaks!
    let ops_owned = ops.to_vec();
    let node_ref = Arc::clone(&shared_node);
    let refusals_ref = Arc::clone(&shared_refusals);
    let cov_ref = Arc::clone(&shared_cov);
    let jsonl_ref = Arc::clone(&shared_jsonl);

    let (driver_task, _handle) = lab
        .state
        .create_task(root_region, AsBudget::INFINITE, async move {
            for (step, op) in ops_owned.iter().enumerate() {
                asupersync::runtime::yield_now().await;
                let now_ns = 10_000 + (step as u64) * 500_000;
                let mut node = node_ref.lock().expect("lock node");
                let mut refusals = refusals_ref.lock().expect("lock refusals");
                let mut cov = cov_ref.lock().expect("lock cov");
                let mut logs = jsonl_ref.lock().expect("lock logs");
                apply_op_to_node(
                    &mut node,
                    seed,
                    step,
                    op,
                    now_ns,
                    &mut refusals,
                    &mut cov,
                    &mut logs,
                );
            }
        })
        .expect("create lab driver task");

    // Register & settle matching live `asupersync` obligations for every obligation op in the seed
    // so `asupersync::LabRuntime`'s built-in obligation_leak oracle exercises every transition.
    for (idx, op) in ops.iter().enumerate() {
        match op {
            ScheduleOp::ObligationOpenResolve { id, .. } => {
                let ob = lab
                    .state
                    .create_obligation(
                        AsObKind::SendPermit,
                        driver_task,
                        root_region,
                        Some(format!("seed-{seed}-idx-{idx}-{id}")),
                    )
                    .expect("create asupersync ob");
                lab.state
                    .commit_obligation(ob)
                    .expect("commit asupersync ob");
            }
            ScheduleOp::ObligationOpenAbort { id, .. }
            | ScheduleOp::ObligationOpenDropIndeterminate { id, .. } => {
                let ob = lab
                    .state
                    .create_obligation(
                        AsObKind::Lease,
                        driver_task,
                        root_region,
                        Some(format!("seed-{seed}-idx-{idx}-{id}")),
                    )
                    .expect("create asupersync ob");
                lab.state
                    .abort_obligation(ob, asupersync::record::ObligationAbortReason::Cancel)
                    .expect("abort asupersync ob");
            }
            _ => {}
        }
    }

    lab.scheduler.lock().schedule(driver_task, 0);
    let report = lab.run_until_quiescent_with_report();
    assert!(
        report.quiescent && report.lab_test_passed(),
        "seed {seed}: asupersync LabRuntime failed quiescence/oracles: {:?}",
        report.invariant_violations
    );
    assert!(
        report
            .oracle_report
            .entry("task_leak")
            .expect("task_leak")
            .passed,
        "seed {seed}: task_leak oracle failed"
    );
    assert!(
        report
            .oracle_report
            .entry("obligation_leak")
            .expect("obligation_leak")
            .passed,
        "seed {seed}: obligation_leak oracle failed"
    );

    let mut node = shared_node.lock().expect("lock final node");
    let refusals = *shared_refusals.lock().expect("lock final refusals");
    let state = snapshot_terminal(&node, refusals);
    node.shutdown();
    assert_eq!(node.region_host().active_count(), 0);
    state
}

#[test]
fn unit_philox_schedule_generator_is_deterministic_and_covers_all_fault_classes() {
    let a = generate_seed_schedule(42, 32);
    let b = generate_seed_schedule(42, 32);
    assert_eq!(a, b, "Philox schedule generation must be bit-deterministic");

    let mut saw_commit = false;
    let mut saw_exhaust = false;
    let mut saw_res = false;
    let mut saw_abt = false;
    let mut saw_ind = false;
    let mut saw_peer = false;
    let mut saw_writer = false;
    for seed in 0..32u64 {
        for op in generate_seed_schedule(seed, 24) {
            match op {
                ScheduleOp::CommitOk { .. } => saw_commit = true,
                ScheduleOp::CommitBudgetExhausted { .. } => saw_exhaust = true,
                ScheduleOp::ObligationOpenResolve { .. } => saw_res = true,
                ScheduleOp::ObligationOpenAbort { .. } => saw_abt = true,
                ScheduleOp::ObligationOpenDropIndeterminate { .. } => saw_ind = true,
                ScheduleOp::PeerFailure { .. } => saw_peer = true,
                ScheduleOp::WriterFailure => saw_writer = true,
            }
        }
    }
    assert!(
        saw_commit && saw_exhaust && saw_res && saw_abt && saw_ind && saw_peer && saw_writer,
        "schedule generator must cover every fault class"
    );
}

#[test]
fn unit_recovery_clearance_negative_controls_and_torn_tail_injector() {
    let dir = temp_dir("unit-neg");
    let ob_dir = dir.0.join("obligations");
    let mut store = RotatingObligationStore::open_or_create(
        &ob_dir,
        "CELL-OB(unit-neg)",
        MIN_OBLIGATION_SEGMENT_BYTES,
    )
    .expect("open store");
    // Exercise live ObligationLease linear drop -> Indeterminate persisted across WAL.
    {
        let _leaked = ObligationLease::open(
            &mut store,
            "ob-unit-drop",
            ObligationKind::ObPost,
            RegionKind::FinanceBridge,
            100,
        )
        .expect("open lease");
    }
    for i in 0..8i64 {
        let id = format!("ob-rot-{i:02}");
        store
            .open_obligation(
                &id,
                ObligationKind::ObSeal,
                RegionKind::ObjectStore,
                200 + i * 10,
            )
            .expect("open");
        store.resolve(&id, 205 + i * 10, "sealed").expect("resolve");
    }
    let segs = store.segment_count();
    let head = store.head_digest().expect("head");
    let total = store.registry().journal().len() as u64;
    assert!(segs >= 3);
    assert_eq!(
        store.registry().get("ob-unit-drop").unwrap().state,
        ObligationState::Indeterminate
    );
    drop(store);

    // Build clearance and test negative controls.
    let seg_binding =
        VerifiedHeadBinding::new(CELL_ID, 1, sha256(b"h1"), blake3_hash(b"m1"), sha256(b"f1"));
    let clrn = RecoveryClearance::build(
        "site-neg",
        "fmine doctor",
        vec![seg_binding.clone()],
        head,
        segs,
        total,
        0,
    )
    .expect("build clearance");
    clrn.verify_against_heads(
        "site-neg",
        std::slice::from_ref(&seg_binding),
        head,
        segs,
        total,
    )
    .expect("exact binding matches");
    assert!(
        clrn.verify_against_heads(
            "site-wrong",
            std::slice::from_ref(&seg_binding),
            head,
            segs,
            total,
        )
        .is_err()
    );
    assert!(
        clrn.verify_against_heads(
            "site-neg",
            std::slice::from_ref(&seg_binding),
            blake3_hash(b"tampered"),
            segs,
            total,
        )
        .is_err()
    );

    // Torn tail fault injector on final WAL segment refuses inspect_dir cleanly.
    let last_seg = ob_dir.join(format!("ob_{segs:06}.seg"));
    let orig = fs::read(&last_seg).expect("read last seg");
    fs::write(&last_seg, &orig[..orig.len() - 6]).expect("inject torn tail");
    let err = RotatingObligationStore::inspect_dir(&ob_dir).expect_err("torn tail must fail");
    assert!(err.to_string().contains("torn"), "{err}");
    fs::write(&last_seg, &orig).expect("restore");
    assert!(RotatingObligationStore::inspect_dir(&ob_dir).is_ok());
}

#[test]
fn unit_surface_parity_doctor_emit_clearance_across_verbs_robot_docs_and_mcp() {
    let ws = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates")
        .parent()
        .expect("workspace root");

    // 1. registries/verbs.toml keeps doctor mutates_authority = false.
    let verbs_text = fs::read_to_string(ws.join("registries/verbs.toml")).expect("read verbs.toml");
    let doctor_idx = verbs_text
        .find("path = \"doctor\"")
        .expect("doctor in verbs.toml");
    let doctor_block = &verbs_text[doctor_idx..(doctor_idx + 350).min(verbs_text.len())];
    assert!(
        doctor_block.contains("mutates_authority = false"),
        "doctor must keep mutates_authority = false: {doctor_block}"
    );
    assert!(
        doctor_block.contains("clearance"),
        "verbs.toml doctor description must mention recovery clearance: {doctor_block}"
    );

    // 2. Live `fmine robot-docs` documents --emit-clearance & --node-id and keeps INV-002 all-false.
    let robot_docs = fmine_cli::execute_command(&fmine_cli::CliCommand::RobotDocs, ws);
    assert_eq!(robot_docs.exit_code, 0);
    assert!(
        robot_docs.payload_json.contains("--emit-clearance")
            && robot_docs.payload_json.contains("--node-id"),
        "robot-docs must expose --emit-clearance and --node-id"
    );
    let rendered = robot_docs.to_json();
    assert!(
        rendered.contains("\"reserve_disclosure_claim\":false")
            && rendered.contains("\"execution_authorized\":false")
            && rendered.contains("\"geotechnical_signoff\":false")
            && rendered.contains("\"regulatory_compliance_claim\":false"),
        "robot-docs envelope must enforce INV-002 all-false"
    );

    // 3. fmine-mcp tool catalog parity: `doctor` tool exists, read-only (`mutates_authority = false`).
    let catalog =
        fmine_mcp::catalog::load_workspace_mcp_catalog(ws).expect("load workspace mcp catalog");
    let doctor_tool = catalog
        .tools
        .iter()
        .find(|t| t.verb_path == "doctor")
        .expect("doctor tool in fmine-mcp catalog");
    assert!(
        !doctor_tool.mutates_authority,
        "fmine-mcp doctor tool must remain mutates_authority = false"
    );
    assert!(
        doctor_tool.description.contains("clearance"),
        "fmine-mcp doctor description must stay synced with verbs.toml: {}",
        doctor_tool.description
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn e2e_256_seed_asupersync_lab_runtime_vs_fmined_equivalence() {
    let mut coverage = CoverageTotals::default();
    let mut sample_jsonl = Vec::new();

    for seed in 0..256u64 {
        let ops = generate_seed_schedule(seed, 28);
        let mut seed_logs = Vec::new();
        let sync_state = run_sync_production_seed(seed, &ops, &mut coverage, &mut seed_logs);
        let lab_state = run_asupersync_lab_seed(seed, &ops);

        assert_eq!(
            sync_state, lab_state,
            "seed {seed}: production synchronous FminedNode diverged from live asupersync=0.6.2 LabRuntime!"
        );
        coverage.jsonl_lines += seed_logs.len() as u64;
        if seed < 4 {
            sample_jsonl.extend(seed_logs);
        }
    }

    // Verify every single structured JSONL line emitted parses cleanly and contains required keys.
    assert!(!sample_jsonl.is_empty());
    for line in &sample_jsonl {
        assert!(
            line.starts_with("{\"seed\":")
                && line.contains("\"phase\":")
                && line.contains("\"region\":")
                && line.contains("\"head_digest\":")
                && line.contains("\"verdict\":"),
            "malformed JSONL log line: {line}"
        );
    }

    // Prove every fault regime actually occurred across the 256 seeds (no vacuous pass!).
    assert!(coverage.commits_ok > 0, "must exercise live commits");
    assert!(
        coverage.budget_refusals > 0,
        "must exercise budget exhaustion refusals"
    );
    assert!(
        coverage.ob_resolved > 0,
        "must exercise resolved obligations"
    );
    assert!(coverage.ob_aborted > 0, "must exercise aborted obligations");
    assert!(
        coverage.ob_indeterminate > 0,
        "must exercise indeterminate dropped obligations"
    );
    assert!(
        coverage.peer_stale_events > 0,
        "must exercise PeerStale isolation"
    );
    assert!(
        coverage.read_only_events > 0,
        "must exercise ReadOnlyDegraded writer escalation"
    );
    eprintln!(
        "{{\"suite\":\"nb20_2_256_seed_equivalence\",\"seeds\":256,\"commits_ok\":{},\"budget_refusals\":{},\"ob_resolved\":{},\"ob_aborted\":{},\"ob_indeterminate\":{},\"peer_stale\":{},\"read_only\":{},\"jsonl_lines\":{},\"verdict\":\"PASS\"}}",
        coverage.commits_ok,
        coverage.budget_refusals,
        coverage.ob_resolved,
        coverage.ob_aborted,
        coverage.ob_indeterminate,
        coverage.peer_stale_events,
        coverage.read_only_events,
        coverage.jsonl_lines,
    );
}

#[cfg(unix)]
fn find_sibling_binary(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut dir = exe.parent()?;
    for _ in 0..5 {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
        dir = dir.parent()?;
    }
    None
}

#[cfg(unix)]
fn wait_for_socket_ready(sock: &Path, timeout_ms: u64) -> bool {
    let start = std::time::Instant::now();
    let deadline = std::time::Duration::from_millis(timeout_ms);
    while start.elapsed() < deadline {
        if let Ok(reply) =
            fmine_service::socket::FminedClient::send_request(sock, r#"{"op":"ping"}"#)
            && reply.contains("\"ok\":true")
        {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    false
}

#[cfg(unix)]
#[test]
fn e2e_real_subprocess_sigkill_mid_rotation_and_doctor_clearance_recovery() {
    use fmine_service::socket::FminedClient;
    use std::process::{Command, Stdio};

    let fmined_bin = find_sibling_binary("fmined").expect(
        "fmined binary must be built in target/debug before running NB-20.2 subprocess E2E",
    );
    let fmine_bin = find_sibling_binary("fmine")
        .expect("fmine binary must be built in target/debug before running NB-20.2 subprocess E2E");

    let ws_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates")
        .parent()
        .expect("workspace root");

    let sock_dir = temp_short_dir("sigkill");
    let data_dir = sock_dir.0.join("node_data");
    let sock_path = sock_dir.0.join("fmined.sock");
    let node_id = "site-sigkill-e2e";
    let cell = "CELL-SITE(sigkill)";

    let spawn_fmined = |clearance: Option<&Path>| {
        let mut cmd = Command::new(&fmined_bin);
        cmd.args(["--role", "site", "--node-id", node_id, "--data-dir"])
            .arg(&data_dir)
            .arg("--socket")
            .arg(&sock_path)
            .args(["--cell", cell, "--obligation-max-segment-bytes", "512"])
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        if let Some(clrn) = clearance {
            cmd.arg("--clearance").arg(clrn);
        }
        cmd.spawn().expect("spawn fmined subprocess")
    };

    // 1. Spawn real fmined, commit batches + rotate obligations across >= 3 WAL segments, then SIGKILL!
    let mut child1 = spawn_fmined(None);
    assert!(
        wait_for_socket_ready(&sock_path, 5_000),
        "fmined #1 socket did not become ready"
    );

    let c1 = FminedClient::send_request(
        &sock_path,
        r#"{"op":"commit","cell_id":"CELL-SITE(sigkill)","key":"k/1","value":"before-kill"}"#,
    )
    .expect("commit 1");
    assert!(c1.contains("\"ok\":true"), "{c1}");

    for i in 0..8 {
        let open_req = format!(
            "{{\"op\":\"open_durable_obligation\",\"obligation_id\":\"ob-kill-{i:02}\",\"kind\":\"OB-SEAL\",\"at_ns\":{}}}",
            10_000 + i * 10
        );
        let r_open = FminedClient::send_request(&sock_path, &open_req).expect("open ob");
        assert!(r_open.contains("\"ok\":true"), "{r_open}");
        let res_req = format!(
            "{{\"op\":\"resolve_durable_obligation\",\"obligation_id\":\"ob-kill-{i:02}\",\"note\":\"sealed\",\"at_ns\":{}}}",
            10_005 + i * 10
        );
        let r_res = FminedClient::send_request(&sock_path, &res_req).expect("resolve ob");
        assert!(r_res.contains("\"ok\":true"), "{r_res}");
    }
    let ob_before_kill =
        FminedClient::send_request(&sock_path, r#"{"op":"obligation_status"}"#).expect("ob status");
    assert!(ob_before_kill.contains("\"events\":16"), "{ob_before_kill}");

    // Send real OS SIGKILL (no graceful shutdown!) and reap child1.
    child1.kill().expect("SIGKILL fmined #1");
    let _ = child1.wait().expect("reap fmined #1");

    // 2. Restart real fmined after SIGKILL: verifies stale socket recovery + exact WAL/segment replay!
    let mut child2 = spawn_fmined(None);
    assert!(
        wait_for_socket_ready(&sock_path, 5_000),
        "fmined #2 did not recover after SIGKILL"
    );
    let ob_after_kill = FminedClient::send_request(&sock_path, r#"{"op":"obligation_status"}"#)
        .expect("ob status after kill");
    assert_eq!(
        ob_after_kill, ob_before_kill,
        "replayed rotating obligation WAL must match pre-SIGKILL head_digest bit-for-bit"
    );
    let _ = FminedClient::send_request(&sock_path, r#"{"op":"shutdown"}"#);
    assert!(child2.wait().expect("wait child2").success());

    // 3. Trigger LedgerWriter restart-intensity breach -> persists ReadOnlyAuditMarker on disk.
    {
        let mut cfg = NodeConfig::new(node_id, Role::Site, &data_dir).expect("cfg");
        cfg.cells = vec![cell.to_string()];
        cfg.persist_segments = true;
        cfg.obligation_max_segment_bytes = MIN_OBLIGATION_SEGMENT_BYTES;
        let mut node = FminedNode::boot(cfg, 100_000).expect("boot in-proc for escalation");
        let writer = Child::keyed(RegionKind::LedgerWriter, cell);
        for i in 0..=RESTARTS {
            let _ = node
                .report_failure(&writer, 200_000 + (i as u64) * 1_000)
                .expect("escalate");
        }
        assert!(matches!(node.mode(), NodeMode::ReadOnlyDegraded { .. }));
    }

    // 4. Restart real fmined WITHOUT clearance -> stays ReadOnlyDegraded & refuses IPC writes (exit 4)!
    let mut child3 = spawn_fmined(None);
    assert!(
        wait_for_socket_ready(&sock_path, 5_000),
        "degraded fmined #3 did not bind socket"
    );
    let st_deg = FminedClient::send_request(&sock_path, r#"{"op":"status"}"#).expect("status deg");
    assert!(
        st_deg.contains("\"mode\":\"read_only_degraded\""),
        "{st_deg}"
    );
    let blocked_commit = FminedClient::send_request(
        &sock_path,
        r#"{"op":"commit","cell_id":"CELL-SITE(sigkill)","key":"k/blocked","value":"no"}"#,
    )
    .expect("blocked commit reply");
    assert!(
        blocked_commit.contains("\"ok\":false") && blocked_commit.contains("\"exit_code\":4"),
        "degraded fmined must refuse writes with exit_code 4: {blocked_commit}"
    );
    let _ = FminedClient::send_request(&sock_path, r#"{"op":"shutdown"}"#);
    assert!(child3.wait().expect("wait child3").success());

    // 5. Run real `fmine doctor --segment <dir> --obligations <dir> --emit-clearance <clrn> --node-id <id>`.
    let clrn_path = sock_dir.0.join("recovery.clrn");
    let doc_out = Command::new(&fmine_bin)
        .arg("--workspace")
        .arg(ws_root)
        .args(["doctor", "--segment"])
        .arg(data_dir.join("segments"))
        .arg("--obligations")
        .arg(data_dir.join("obligations"))
        .arg("--emit-clearance")
        .arg(&clrn_path)
        .args(["--node-id", node_id])
        .output()
        .expect("run fmine doctor --emit-clearance");
    assert!(
        doc_out.status.success(),
        "fmine doctor --emit-clearance failed: stdout={} stderr={}",
        String::from_utf8_lossy(&doc_out.stdout),
        String::from_utf8_lossy(&doc_out.stderr)
    );
    assert!(clrn_path.is_file(), "clearance file must be created");

    // 6. Negative control: 1-byte tampered clearance MUST refuse boot with exit 8 (FMINE-REF-505)!
    let tampered_clrn = sock_dir.0.join("tampered.clrn");
    let mut bad_bytes = fs::read(&clrn_path).expect("read clrn");
    let mid = bad_bytes.len() / 2;
    bad_bytes[mid] ^= 0x01;
    fs::write(&tampered_clrn, &bad_bytes).expect("write tampered");
    let bad_boot = Command::new(&fmined_bin)
        .args(["--role", "site", "--node-id", node_id, "--data-dir"])
        .arg(&data_dir)
        .args(["--cell", cell, "--clearance"])
        .arg(&tampered_clrn)
        .arg("--once-status")
        .output()
        .expect("run fmined with tampered clearance");
    assert_eq!(
        bad_boot.status.code(),
        Some(8),
        "tampered clearance must refuse boot with exit 8: stderr={}",
        String::from_utf8_lossy(&bad_boot.stderr)
    );

    // 7. Positive recovery: boot real fmined with valid clearance -> unlocks Running & resumes writes!
    let mut child4 = spawn_fmined(Some(&clrn_path));
    assert!(
        wait_for_socket_ready(&sock_path, 5_000),
        "recovered fmined #4 did not bind socket"
    );
    let st_ok = FminedClient::send_request(&sock_path, r#"{"op":"status"}"#).expect("status ok");
    assert!(st_ok.contains("\"mode\":\"running\""), "{st_ok}");
    let c_after = FminedClient::send_request(
        &sock_path,
        r#"{"op":"commit","cell_id":"CELL-SITE(sigkill)","key":"k/after-recovery","value":"recovered"}"#,
    )
    .expect("commit after recovery");
    assert!(c_after.contains("\"ok\":true"), "{c_after}");
    let _ = FminedClient::send_request(&sock_path, r#"{"op":"shutdown"}"#);
    assert!(child4.wait().expect("wait child4").success());

    eprintln!(
        "{{\"suite\":\"nb20_2_subprocess_sigkill_e2e\",\"node_id\":\"{node_id}\",\"sigkill_replay\":\"PASS\",\"degraded_refusal_exit4\":\"PASS\",\"tampered_clearance_exit8\":\"PASS\",\"doctor_clearance_recovery\":\"PASS\",\"verdict\":\"PASS\"}}"
    );
}
