//! `INT-AS-001b` (`BD-257`, `BD-337`, plan §34.2) end-to-end admission test covering criteria 1–8
//! against the live pinned `asupersync =0.6.2` (`a5d23e8dd2c8d776bd02e2da8e38e6296600e84c`) runtime
//! and recording a typed `FMT-LEDGER-1` admission batch into `CELL-DEC`.

#![cfg(not(target_arch = "wasm32"))]

use std::collections::BTreeSet;
use std::path::PathBuf;

use asupersync::lab::{LabConfig, LabRuntime};
use asupersync::record::ObligationKind as AsObligationKind;
use asupersync::record::region::RegionState;
use asupersync::types::{Budget, Outcome};

use fmine_authz::residency::{DataClass, ResidencyRegistry};
use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor};
use fmine_core::hash::sha256;
use fmine_evidence::RefusalCode;
use fmine_lab::cap_audit::audit_all_runtime_capability_profiles;
use fmine_lab::chaos::CrashPack;
use fmine_lab::invariance::asupersync_c8::{
    AsupersyncDiagMode, Criterion8Mutation, GovernorMode, LabProtocol,
    run_protocol_in_asupersync_lab, run_protocol_in_production_runtime,
    verify_asupersync_criterion_8_matrix,
};
use fmine_ledger::batch::{
    DeltaBatch, DeltaKind, DeltaOp, FMT_LEDGER_V1, GENESIS_PREV_HASH, Witness, WitnessKind,
};
use fmine_ledger::l0::L0Ledger;
use fmine_object::cas::{CasManifest, chunk_bytes};
use fmine_object::store::CasStore;
use fmine_runtime::obligations::{DurableObligationRegistry, ObligationKind, ObligationState};
use fmine_runtime::region::RegionKind;
use fmine_sync::receipt::{ResumableTransfer, TransferPhase};
use fmine_sync::residency_plan::{SyncTransferItem, plan_residency_filtered_sync};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn test_int_as_001b_criteria_1_through_8_and_cell_dec_admission_record() {
    let root = workspace_root();

    // -------------------------------------------------------------------------
    // Criterion 1: same end-to-end scenario passes under production AND lab time
    // with byte-identical authoritative digests.
    // -------------------------------------------------------------------------
    for protocol in LabProtocol::ALL {
        let lab_row = run_protocol_in_asupersync_lab(
            protocol,
            42,
            AsupersyncDiagMode::Default,
            GovernorMode::Enabled,
            Criterion8Mutation::None,
        )
        .expect("lab runtime execution succeeds");
        let prod_off = run_protocol_in_production_runtime(protocol, AsupersyncDiagMode::Off, false)
            .expect("production runtime (governor off) succeeds");
        let prod_on = run_protocol_in_production_runtime(protocol, AsupersyncDiagMode::Full, true)
            .expect("production runtime (governor on) succeeds");
        assert_eq!(
            prod_off,
            lab_row.auth_digest,
            "criterion 1 mismatch (prod off vs lab) for {}",
            protocol.as_str()
        );
        assert_eq!(
            prod_on,
            lab_row.auth_digest,
            "criterion 1 mismatch (prod on vs lab) for {}",
            protocol.as_str()
        );
    }

    // -------------------------------------------------------------------------
    // Criterion 2 & 4 (live asupersync oracles):
    // - Clean region close leaves zero leaked tasks or obligations.
    // - Deliberate leaked obligation is caught fail-closed by `obligation_leak`.
    // -------------------------------------------------------------------------
    {
        let mut clean_lab = LabRuntime::new(LabConfig::new(7).panic_on_leak(true));
        let region = clean_lab.state.create_root_region(Budget::INFINITE);
        let (task, _handle) = clean_lab
            .state
            .create_task(region, Budget::INFINITE, async {
                asupersync::runtime::yield_now().await;
            })
            .expect("create task");
        let ob = clean_lab
            .state
            .create_obligation(
                AsObligationKind::SendPermit,
                task,
                region,
                Some("int-as-001b-committed-permit".to_string()),
            )
            .expect("create obligation");
        clean_lab
            .state
            .commit_obligation(ob)
            .expect("commit obligation before region close");
        clean_lab.scheduler.lock().schedule(task, 0);
        let report = clean_lab.run_until_quiescent_with_report();
        assert!(report.quiescent, "clean lab must reach quiescence");
        assert!(
            report.lab_test_passed(),
            "clean lab oracles must pass: {:?}",
            report.invariant_violations
        );
        assert!(
            report
                .oracle_report
                .entry("task_leak")
                .expect("task_leak oracle registered")
                .passed,
            "clean close must satisfy task_leak oracle"
        );
        assert!(
            report
                .oracle_report
                .entry("obligation_leak")
                .expect("obligation_leak oracle registered")
                .passed,
            "clean close must satisfy obligation_leak oracle"
        );
    }

    {
        // Negative control (criterion 2): leaked task still alive when region closes MUST be
        // detected by asupersync's task_leak oracle.
        let mut task_leak_lab = LabRuntime::new(LabConfig::new(7).panic_on_leak(false));
        let region = task_leak_lab.state.create_root_region(Budget::INFINITE);
        let (_task, _handle) = task_leak_lab
            .state
            .create_task(region, Budget::INFINITE, async {
                asupersync::runtime::yield_now().await;
            })
            .expect("create leaked task");
        task_leak_lab
            .state
            .region(region)
            .expect("region exists")
            .set_state(RegionState::Closed);
        let report = task_leak_lab.report();
        let tleak = report
            .oracle_report
            .entry("task_leak")
            .expect("task_leak oracle registered");
        assert!(
            !tleak.passed,
            "asupersync task_leak oracle MUST detect uncompleted task surviving region close"
        );
    }

    {
        // Negative control: deliberate obligation leak MUST be detected by asupersync's oracle.
        let mut leaky_lab = LabRuntime::new(LabConfig::new(7).panic_on_leak(false));
        let region = leaky_lab.state.create_root_region(Budget::INFINITE);
        let (task, _handle) = leaky_lab
            .state
            .create_task(region, Budget::INFINITE, async {})
            .expect("create leaky task");
        leaky_lab
            .state
            .create_obligation(
                AsObligationKind::SendPermit,
                task,
                region,
                Some("deliberate-int-as-001b-leak".to_string()),
            )
            .expect("create deliberate leak");
        leaky_lab
            .state
            .update_task(task, |rec| rec.complete(Outcome::Ok(())))
            .expect("complete task");
        leaky_lab
            .state
            .region(region)
            .expect("region exists")
            .set_state(RegionState::Closed);
        let report = leaky_lab.report();
        let leak = report
            .oracle_report
            .entry("obligation_leak")
            .expect("obligation_leak oracle registered");
        assert!(
            !leak.passed,
            "asupersync obligation_leak oracle MUST detect deliberate leak"
        );
    }

    // -------------------------------------------------------------------------
    // Criterion 3, 4 & 7 (durable ObligationRegistry crash-replay PO-BED-5 + progress certificate on
    // drain + ATP/CAS OB-SEAL resume):
    // -------------------------------------------------------------------------
    let tmp_guard = TempDirGuard(
        std::env::temp_dir().join(format!("fmine_int_as_001b_{}", std::process::id())),
    );
    let tmp = &tmp_guard.0;
    let _ = std::fs::remove_dir_all(tmp);
    std::fs::create_dir_all(tmp).expect("create temp dir");

    // Criterion 4 (FrankenMining DurableObligationRegistry crash replay: PO-BED-5):
    // Open obligations survive restart and block region close; resolved/aborted terminal states
    // replay identically and allow close.
    let ob_seg_path = tmp.join("ob_journal.fms");
    {
        let mut reg = DurableObligationRegistry::create(&ob_seg_path, "CELL-OB-INT-AS-001B")
            .expect("create durable obligation segment");
        reg.open_obligation(
            "ob-post-1",
            ObligationKind::ObPost,
            RegionKind::FinanceBridge,
            100,
        )
        .expect("open OB-POST");
        reg.open_obligation("ob-seal-1", ObligationKind::ObSeal, RegionKind::Sync, 100)
            .expect("open OB-SEAL");
        assert!(
            reg.check_region_close(RegionKind::FinanceBridge).is_err(),
            "open OB-POST must block region close"
        );
    }
    {
        // Reopen after simulated process restart: both open obligations must still block close.
        let mut reopened = DurableObligationRegistry::open(&ob_seg_path)
            .expect("replay durable obligation segment");
        assert!(
            reopened
                .check_region_close(RegionKind::FinanceBridge)
                .is_err(),
            "replayed open OB-POST must still block region close"
        );
        reopened
            .resolve("ob-post-1", 200, "committed to FA")
            .expect("resolve OB-POST");
        reopened
            .abort("ob-seal-1", 250, "explicitly aborted after timeout")
            .expect("abort OB-SEAL");
        assert_eq!(
            reopened
                .registry()
                .get("ob-post-1")
                .expect("ob-post-1")
                .state,
            ObligationState::Resolved
        );
        assert_eq!(
            reopened
                .registry()
                .get("ob-seal-1")
                .expect("ob-seal-1")
                .state,
            ObligationState::Aborted
        );
        reopened
            .check_region_close(RegionKind::FinanceBridge)
            .expect("FinanceBridge closes with 0 open obligations");
        reopened
            .check_region_close(RegionKind::Sync)
            .expect("Sync closes with 0 open obligations");
    }

    let store = CasStore::open(tmp.join("cas")).expect("open CasStore");
    let receipt_path = tmp.join("ob_seal.obsr");

    let payload: Vec<u8> = (0u32..8_192).map(|i| ((i * 17 + 3) % 251) as u8).collect();
    let chunked = chunk_bytes(&payload, 4_096).expect("chunk 8 KiB payload");
    let chunk_refs = chunked.iter().map(|(r, _)| *r).collect();
    let manifest =
        CasManifest::from_chunks("application/vnd.fmine.int-as-001b.v1", 4_096, chunk_refs)
            .expect("manifest");
    {
        let mut xfer = ResumableTransfer::start_request(
            "xfer-int-as-001b",
            "lease-e1",
            manifest.clone(),
            &receipt_path,
        )
        .expect("start_request");
        xfer.drain_chunk(&store, chunked[0].0.sha256, chunked[0].1, &receipt_path)
            .expect("drain chunk 0");
        assert!(!store.has_manifest(&manifest.root_digest));
    }
    let mut resumed = ResumableTransfer::resume_from_receipt(&receipt_path).expect("resume");
    assert_eq!(resumed.receipt().phase, TransferPhase::Draining);
    resumed
        .drain_chunk(&store, chunked[1].0.sha256, chunked[1].1, &receipt_path)
        .expect("drain chunk 1");
    let qproof = resumed
        .finalize(&store, &receipt_path)
        .expect("finalize emits progress/quiescence certificate");
    assert_eq!(qproof.published_root, manifest.root_digest);
    assert_eq!(qproof.total_chunks, 2);
    assert_ne!(qproof.proof_digest.0, [0u8; 32]);

    // -------------------------------------------------------------------------
    // Criterion 5 (capability narrowing dynamic audit, PO-BED-8, BD-097):
    // -------------------------------------------------------------------------
    let cap_report = audit_all_runtime_capability_profiles().expect("PO-BED-8 audit passes");
    assert_eq!(cap_report.roles_verified, 4);
    assert!(cap_report.total_regions_checked > 0);

    // -------------------------------------------------------------------------
    // Criterion 6 (routing/residency scope boundary: live registries/residency.toml):
    // -------------------------------------------------------------------------
    let residency =
        ResidencyRegistry::load_from_root(&root).expect("load registries/residency.toml");
    let disallowed = vec![SyncTransferItem {
        cell_id: "CELL-SITE(reko_diq)".to_string(),
        origin_country: "PK".to_string(),
        destination_country: "CA".to_string(),
        data_class: DataClass::Geoscience,
        is_aggregate: false,
        payload_bytes: 4_096,
    }];
    let res_ref = plan_residency_filtered_sync(&residency, &disallowed, &BTreeSet::new())
        .expect_err("raw PK->CA geoscience must refuse")
        .to_refusal();
    assert_eq!(res_ref.code, RefusalCode::Residency303.as_str());
    assert_eq!(res_ref.exit_code, 7);

    // -------------------------------------------------------------------------
    // Criterion 8 (live asupersync 0.6.2 matrix: 4 protocols × 1,000 seeds × 3 D × 2 A + 4 mutations):
    // -------------------------------------------------------------------------
    let c8 = verify_asupersync_criterion_8_matrix(1_000, Criterion8Mutation::None)
        .expect("criterion 8 24,000-run matrix passes");
    assert_eq!(c8.total_runs, 24_000);
    assert_eq!(c8.protocols.len(), 4);

    for m in [
        Criterion8Mutation::LogCountLeak,
        Criterion8Mutation::UnsortedArrivalOrder,
        Criterion8Mutation::GovernorBranch,
        Criterion8Mutation::SharedSamplerRng,
    ] {
        let div = verify_asupersync_criterion_8_matrix(8, m)
            .expect_err("every criterion 8 mutation must fail");
        let bytes = div.crash_pack.encode_bytes().expect("encode CrashPack");
        let decoded = CrashPack::decode_bytes(&bytes).expect("decode CrashPack");
        assert_eq!(decoded, div.crash_pack);
    }

    // -------------------------------------------------------------------------
    // Typed admission record committed into `CELL-DEC` (`BD-257` acceptance criterion):
    // -------------------------------------------------------------------------
    let mut ledger = L0Ledger::new();
    let lease = ledger
        .create_cell("CELL-DEC", "steward-enterprise-m1")
        .expect("create CELL-DEC");
    let payload_str = format!(
        "gate=INT-AS-001b;asupersync=0.6.2;rev=a5d23e8dd2c8d776bd02e2da8e38e6296600e84c;criteria=1..=8:PASS;c8_runs={};sync_digest={};posting_digest={};effect_digest={};ingest_digest={};open_suite_1=CLOSED",
        c8.total_runs,
        c8.protocols[0].authoritative_digest.to_hex(),
        c8.protocols[1].authoritative_digest.to_hex(),
        c8.protocols[2].authoritative_digest.to_hex(),
        c8.protocols[3].authoritative_digest.to_hex(),
    );
    let op = DeltaOp::new(
        "admission/INT-AS-001b/v1",
        DeltaKind::Put,
        payload_str.as_bytes().to_vec(),
    );
    let witness = Witness::new(
        WitnessKind::Signature,
        "INT-AS-001b",
        sha256(payload_str.as_bytes()),
    );
    let batch = DeltaBatch {
        format_version: FMT_LEDGER_V1,
        cell_id: "CELL-DEC".to_string(),
        epoch: lease.epoch,
        seq: 0,
        prev_hash: GENESIS_PREV_HASH,
        anchor: LedgerAnchor {
            format_version: FMT_ANCHOR_V1,
            cell_id: "CELL-DEC".to_string(),
            ledger_epoch: lease.epoch,
            commit_sequence: 0,
            adapter_registry_epoch: 1,
            schema_epoch: 1,
            policy_epoch: 1,
            privacy_epoch: 1,
            residency_epoch: 1,
            state_root: sha256(payload_str.as_bytes()),
        },
        deltas: vec![op],
        witnesses: vec![witness],
        cross_cell_refs: Vec::new(),
    };
    let batch_digest = ledger
        .commit(&lease, batch)
        .expect("commit INT-AS-001b into CELL-DEC");
    assert_eq!(ledger.committed_count("CELL-DEC").expect("count"), 1);
    let mmr_root = ledger.mmr_root("CELL-DEC").expect("mmr root");
    assert_eq!(
        batch_digest.to_hex(),
        "82734c4875665e34816ad63067976966f1571e7723c0eb0b1813ebc1333d3d99",
        "pinned golden CELL-DEC INT-AS-001b batch_digest"
    );
    assert_eq!(
        mmr_root.to_hex(),
        "4991624f07931f225869cfb319fc21907b100ba209f0cd7d3d43aedb36a781a3",
        "pinned golden CELL-DEC INT-AS-001b mmr_root"
    );
    let snap = ledger.as_of_seq("CELL-DEC", 1).expect("CELL-DEC snapshot");
    assert!(snap.live_keys.contains_key("admission/INT-AS-001b/v1"));
    assert!(snap.open_obligations.is_empty());

    // Print verified digests so --nocapture captures exact FACT values for INT-AS-001b.md.
    println!(
        "INT-AS-001b CELL-DEC batch_digest={}",
        batch_digest.to_hex()
    );
    println!("INT-AS-001b CELL-DEC mmr_root={}", mmr_root.to_hex());
    for p in &c8.protocols {
        println!(
            "INT-AS-001b c8 protocol={} runs={} digest={}",
            p.protocol.as_str(),
            p.total_runs,
            p.authoritative_digest.to_hex()
        );
    }
}
