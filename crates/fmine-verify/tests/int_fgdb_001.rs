//! `INT-FGDB-001` (`BD-126`, `KILL-2`, plan §27.4 & §34.2) end-to-end verification and measured
//! benchmark of the `KILL-2` evidence-lineage projection (`fmine-projection::lineage::LineageStore`:
//! `fsqlite =0.5.1` tables + in-memory adjacency index) across the three named lineage queries:
//! - **Q1 (`ancestors_within_availability_cut`)**: transitive ancestor closure and temporal-cone check.
//! - **Q2 (`downstream_blast_radius`)**: `PO-CORE-4` / `INV-013` transitive downstream staleness cascade.
//! - **Q3 (`lineage_as_of_seq`)**: certified `FOR SYSTEM_TIME AS OF SEQ` historical lineage replay.

#![cfg(not(target_arch = "wasm32"))]
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::time::Instant;

use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor};
use fmine_core::hash::{Digest32, sha256};
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_evidence::RefusalCode;
use fmine_ledger::batch::{DeltaBatch, DeltaKind, DeltaOp, FMT_LEDGER_V1, GENESIS_PREV_HASH};
use fmine_ledger::cell::CellLease;
use fmine_ledger::l0::L0Ledger;
use fmine_projection::lineage::{
    LineageNodeKind, LineageNodeSpec, LineageStatus, LineageStore, encode_node, node_key,
};
use fmine_projection::projection::{Projection, Projector};

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct SyntheticLineageWorld {
    ledger: L0Ledger,
    lease: CellLease,
    last_hash: Digest32,
    next_seq: u64,
    /// Independent ground-truth history: `node_id -> Vec<(seq, LineageNodeSpec)>`.
    truth: BTreeMap<String, Vec<(u64, LineageNodeSpec)>>,
    sample_decision_id: String,
    sample_source_id: String,
    retargeted_source_id: String,
    mid_seq: u64,
    final_seq: u64,
}

fn commit_batch(
    ledger: &mut L0Ledger,
    lease: &CellLease,
    seq: u64,
    prev_hash: Digest32,
    mut ops: Vec<DeltaOp>,
) -> Digest32 {
    ops.sort_by(|a, b| a.key.cmp(&b.key));
    let batch = DeltaBatch {
        format_version: FMT_LEDGER_V1,
        cell_id: lease.cell_id.clone(),
        epoch: lease.epoch,
        seq,
        prev_hash,
        anchor: LedgerAnchor {
            format_version: FMT_ANCHOR_V1,
            cell_id: lease.cell_id.clone(),
            ledger_epoch: lease.epoch,
            commit_sequence: seq,
            adapter_registry_epoch: 1,
            schema_epoch: 1,
            policy_epoch: 1,
            privacy_epoch: 1,
            residency_epoch: 1,
            state_root: sha256(format!("int-fgdb-001:{seq}:{}", ops.len()).as_bytes()),
        },
        deltas: ops,
        witnesses: Vec::new(),
        cross_cell_refs: Vec::new(),
    };
    ledger.commit(lease, batch).expect("commit synthetic batch")
}

/// Builds a deterministic 6-layer mining evidence DAG (`total_nodes` nodes across 10 batches,
/// including mid-history supersessions and late-arriving assay revisions).
fn build_mining_lineage_world(seed: u64, total_nodes: usize) -> SyntheticLineageWorld {
    assert!(total_nodes >= 100);
    let mut rng = PhiloxStream::new(RngKey {
        seed_root: seed,
        partition: 0x0126_0001,
        domain: 0,
        var_group: 0,
        realization: 0,
        brick: 0,
    });

    let n_obs = total_nodes / 4;
    let n_assay = total_nodes / 4;
    let n_model = total_nodes / 5;
    let n_claim = total_nodes / 5;
    let n_forecast = total_nodes / 20;
    let n_decision = total_nodes - (n_obs + n_assay + n_model + n_claim + n_forecast);

    let mut all_specs: Vec<LineageNodeSpec> = Vec::with_capacity(total_nodes);
    let mut layer_ids: [Vec<String>; 6] = Default::default();

    // Layer 0: Observations (t = 1_000 .. 1_000 + n_obs)
    for i in 0..n_obs {
        let id = format!("obs-{i:05}");
        layer_ids[0].push(id.clone());
        all_specs.push(LineageNodeSpec {
            node_id: id,
            kind: LineageNodeKind::Observation,
            available_at_ns: 1_000 + (i as i64),
            status: LineageStatus::Active,
            parents: Vec::new(),
        });
    }

    // Layer 1..=5: each node links to 2..=3 parents from the preceding layer.
    let layer_meta = [
        (1, n_assay, "assay", LineageNodeKind::Assay, 10_000_i64),
        (2, n_model, "model", LineageNodeKind::Model, 20_000_i64),
        (3, n_claim, "claim", LineageNodeKind::Claim, 30_000_i64),
        (
            4,
            n_forecast,
            "forecast",
            LineageNodeKind::Forecast,
            40_000_i64,
        ),
        (
            5,
            n_decision,
            "decision",
            LineageNodeKind::Decision,
            50_000_i64,
        ),
    ];

    for (layer_idx, count, prefix, kind, base_t) in layer_meta {
        let prev_len = layer_ids[layer_idx - 1].len();
        for i in 0..count {
            let id = format!("{prefix}-{i:05}");
            let fan_in = 2 + ((rng.next_u64() as usize) % 2);
            let mut parents = BTreeSet::new();
            for _ in 0..fan_in {
                let p_idx = (rng.next_u64() as usize) % prev_len;
                parents.insert(layer_ids[layer_idx - 1][p_idx].clone());
            }
            // Guarantee dense deterministic chain from obs-00000 -> assay-00000 -> ... -> decision-00000
            if i == 0 {
                parents.insert(layer_ids[layer_idx - 1][0].clone());
            }
            layer_ids[layer_idx].push(id.clone());
            all_specs.push(LineageNodeSpec {
                node_id: id,
                kind,
                available_at_ns: base_t + (i as i64),
                status: LineageStatus::Active,
                parents: parents.into_iter().collect(),
            });
        }
    }

    let mut ledger = L0Ledger::new();
    let lease = ledger
        .create_cell("CELL-LINEAGE-BENCH", "steward-m1")
        .expect("create cell");
    let mut prev = GENESIS_PREV_HASH;
    let mut seq = 0_u64;
    let mut truth: BTreeMap<String, Vec<(u64, LineageNodeSpec)>> = BTreeMap::new();

    // Commit initial DAG across 8 batches (seq 0..=7).
    let chunk_size = all_specs.len().div_ceil(8);
    for chunk in all_specs.chunks(chunk_size) {
        let ops: Vec<DeltaOp> = chunk
            .iter()
            .map(|s| DeltaOp::new(node_key(&s.node_id), DeltaKind::Put, encode_node(s)))
            .collect();
        prev = commit_batch(&mut ledger, &lease, seq, prev, ops);
        for s in chunk {
            truth
                .entry(s.node_id.clone())
                .or_default()
                .push((seq, s.clone()));
        }
        seq += 1;
    }
    let mid_seq = seq - 1; // seq = 7 (clean pre-supersession history)

    // Batch 8: supersession + late-arriving assay (`t = 900_000`) wired into claim-00000,
    // detaching assay-00000 from claim-00000 so Q1 detects a future-availability violation at
    // cut = 60_000 and Q2 verifies retargeted edges do not leave phantom blast-radius links.
    let late_assay = LineageNodeSpec {
        node_id: "assay-late-99999".to_string(),
        kind: LineageNodeKind::Assay,
        available_at_ns: 900_000,
        status: LineageStatus::Active,
        parents: vec![layer_ids[0][1].clone()],
    };
    let superseded_claim0 = LineageNodeSpec {
        node_id: "claim-00000".to_string(),
        kind: LineageNodeKind::Claim,
        available_at_ns: 905_000,
        status: LineageStatus::Active,
        parents: vec!["assay-late-99999".to_string()],
    };
    let recalled_obs = LineageNodeSpec {
        node_id: layer_ids[0][0].clone(),
        kind: LineageNodeKind::Observation,
        available_at_ns: 1_000,
        status: LineageStatus::Recalled,
        parents: Vec::new(),
    };
    let batch8_specs = vec![
        (late_assay, DeltaKind::Put),
        (superseded_claim0, DeltaKind::Supersede),
        (recalled_obs, DeltaKind::Supersede),
    ];
    let ops8: Vec<DeltaOp> = batch8_specs
        .iter()
        .map(|(s, kind)| DeltaOp::new(node_key(&s.node_id), *kind, encode_node(s)))
        .collect();
    prev = commit_batch(&mut ledger, &lease, seq, prev, ops8);
    for (s, _) in batch8_specs {
        truth.entry(s.node_id.clone()).or_default().push((seq, s));
    }
    let final_seq = seq;
    seq += 1;

    SyntheticLineageWorld {
        ledger,
        lease,
        last_hash: prev,
        next_seq: seq,
        truth,
        sample_decision_id: "decision-00000".to_string(),
        sample_source_id: "obs-00000".to_string(),
        retargeted_source_id: "model-00000".to_string(),
        mid_seq,
        final_seq,
    }
}

fn truth_effective<'a>(
    truth: &'a BTreeMap<String, Vec<(u64, LineageNodeSpec)>>,
    id: &str,
    max_seq: u64,
) -> Option<(u64, &'a LineageNodeSpec)> {
    let hist = truth.get(id)?;
    let idx = hist.partition_point(|(s, _)| *s <= max_seq);
    if idx == 0 {
        None
    } else {
        let (s, spec) = &hist[idx - 1];
        Some((*s, spec))
    }
}

fn reference_ancestors(
    truth: &BTreeMap<String, Vec<(u64, LineageNodeSpec)>>,
    root: &str,
    max_seq: u64,
) -> BTreeSet<String> {
    let mut visited = BTreeSet::new();
    let mut q = VecDeque::new();
    visited.insert(root.to_string());
    q.push_back(root.to_string());
    while let Some(cur) = q.pop_front() {
        if let Some((_, spec)) = truth_effective(truth, &cur, max_seq) {
            for p in &spec.parents {
                if truth_effective(truth, p, max_seq).is_some() && visited.insert(p.clone()) {
                    q.push_back(p.clone());
                }
            }
        }
    }
    visited
}

fn reference_blast_radius(
    truth: &BTreeMap<String, Vec<(u64, LineageNodeSpec)>>,
    source: &str,
    max_seq: u64,
) -> BTreeMap<String, u32> {
    let mut rev: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for id in truth.keys() {
        if let Some((_, spec)) = truth_effective(truth, id, max_seq) {
            for p in &spec.parents {
                rev.entry(p.clone()).or_default().insert(id.clone());
            }
        }
    }
    let mut affected = BTreeMap::new();
    let mut q = VecDeque::new();
    q.push_back((source.to_string(), 0_u32));
    while let Some((cur, d)) = q.pop_front() {
        if let Some(children) = rev.get(&cur) {
            for c in children {
                if c != source && !affected.contains_key(c) {
                    affected.insert(c.clone(), d + 1);
                    q.push_back((c.clone(), d + 1));
                }
            }
        }
    }
    affected
}

fn percentile_us(samples_ns: &mut [u128], pct: usize) -> f64 {
    samples_ns.sort_unstable();
    let idx = ((samples_ns.len() - 1) * pct) / 100;
    (samples_ns[idx] as f64) / 1_000.0
}

#[test]
fn test_int_fgdb_001_three_named_queries_parity_rebuild_and_bench() {
    let tmp_guard = TempDirGuard(
        std::env::temp_dir().join(format!("fmine_int_fgdb_001_{}", std::process::id())),
    );
    let tmp = &tmp_guard.0;
    let _ = std::fs::remove_dir_all(tmp);
    std::fs::create_dir_all(tmp).expect("create temp dir");

    // -------------------------------------------------------------------------
    // 1. 1,000-node mining DAG: full parity, disk reopen, rebuild & negative controls
    // -------------------------------------------------------------------------
    let world = build_mining_lineage_world(2026126, 1_000);
    let db_path = tmp.join("lineage_1000.db");
    let t_ingest_start = Instant::now();
    let store = LineageStore::open(&db_path).expect("open LineageStore on disk");
    let mut proj = Projection::open(store).expect("open Projection");
    proj.catch_up_with(&world.ledger, "CELL-LINEAGE-BENCH")
        .expect("catch_up 1,000-node DAG");
    let ingest_1000_ms = t_ingest_start.elapsed().as_secs_f64() * 1_000.0;
    assert_eq!(proj.projector().node_count("CELL-LINEAGE-BENCH"), 1_001);

    // Q1 parity at mid_seq (clean cut=60_000) vs final_seq (violation cut=60_000).
    let q1_mid = proj
        .answer_current(&world.ledger, |p| {
            p.ancestors_within_availability_cut(
                "CELL-LINEAGE-BENCH",
                &world.sample_decision_id,
                60_000,
                world.mid_seq,
            )
        })
        .expect("projection current")
        .value
        .expect("Q1 mid_seq");
    assert!(q1_mid.violations.is_empty());
    assert_eq!(
        q1_mid.ancestors,
        reference_ancestors(&world.truth, &world.sample_decision_id, world.mid_seq)
    );

    let q1_final = proj
        .projector()
        .ancestors_within_availability_cut(
            "CELL-LINEAGE-BENCH",
            &world.sample_decision_id,
            60_000,
            world.final_seq,
        )
        .expect("Q1 final_seq");
    assert_eq!(q1_final.violations.len(), 2);
    assert_eq!(
        q1_final.ancestors,
        reference_ancestors(&world.truth, &world.sample_decision_id, world.final_seq)
    );
    assert!(q1_final.ancestors.contains("assay-late-99999"));
    assert!(!q1_mid.ancestors.contains("assay-late-99999"));

    // Q2 parity (downstream blast radius) on both obs-00000 and retargeted model-00000!
    for (src, seq) in [
        (world.sample_source_id.as_str(), world.mid_seq),
        (world.sample_source_id.as_str(), world.final_seq),
        (world.retargeted_source_id.as_str(), world.mid_seq),
        (world.retargeted_source_id.as_str(), world.final_seq),
    ] {
        let q2 = proj
            .projector()
            .downstream_blast_radius("CELL-LINEAGE-BENCH", src, seq)
            .expect("Q2");
        let expected = reference_blast_radius(&world.truth, src, seq);
        assert_eq!(q2.affected, expected, "Q2 parity mismatch for {src}@{seq}");
    }

    // Q3 parity (`FOR SYSTEM_TIME AS OF SEQ`) at mid_seq vs final_seq.
    let q3_mid = proj
        .projector()
        .lineage_as_of_seq(
            "CELL-LINEAGE-BENCH",
            &world.sample_decision_id,
            world.mid_seq,
        )
        .expect("Q3 mid_seq");
    let q3_final = proj
        .projector()
        .lineage_as_of_seq(
            "CELL-LINEAGE-BENCH",
            &world.sample_decision_id,
            world.final_seq,
        )
        .expect("Q3 final_seq");
    assert_ne!(q3_mid.subgraph_digest, q3_final.subgraph_digest);
    assert!(!q3_mid.nodes.contains_key("assay-late-99999"));
    assert!(q3_final.nodes.contains_key("assay-late-99999"));

    // Reopen from disk + certified Projection::rebuild parity!
    drop(proj);
    let t_reopen_start = Instant::now();
    let reopened = Projection::open(LineageStore::open(&db_path).expect("reopen")).expect("proj");
    let reopen_1000_ms = t_reopen_start.elapsed().as_secs_f64() * 1_000.0;
    assert_eq!(
        reopened
            .projector()
            .ancestors_within_availability_cut(
                "CELL-LINEAGE-BENCH",
                &world.sample_decision_id,
                60_000,
                world.final_seq
            )
            .unwrap()
            .digest,
        q1_final.digest
    );
    assert_eq!(
        reopened
            .projector()
            .lineage_as_of_seq(
                "CELL-LINEAGE-BENCH",
                &world.sample_decision_id,
                world.mid_seq
            )
            .unwrap()
            .subgraph_digest,
        q3_mid.subgraph_digest
    );

    let rebuilt =
        Projection::rebuild(&world.ledger, LineageStore::open_in_memory().unwrap()).unwrap();
    assert_eq!(rebuilt.anchor(), reopened.anchor());
    assert_eq!(
        rebuilt
            .projector()
            .lineage_as_of_seq(
                "CELL-LINEAGE-BENCH",
                &world.sample_decision_id,
                world.mid_seq
            )
            .unwrap()
            .subgraph_digest,
        q3_mid.subgraph_digest
    );

    // Negative control: malformed lineage payload fails apply & rolls back without moving mark.
    let mut bad_store = LineageStore::open(&db_path).expect("reopen for negative control");
    let marks_before = bad_store.stored_marks().expect("marks before");
    let bad_batch = DeltaBatch {
        format_version: FMT_LEDGER_V1,
        cell_id: world.lease.cell_id.clone(),
        epoch: world.lease.epoch,
        seq: world.next_seq,
        prev_hash: world.last_hash,
        anchor: LedgerAnchor {
            format_version: FMT_ANCHOR_V1,
            cell_id: world.lease.cell_id.clone(),
            ledger_epoch: world.lease.epoch,
            commit_sequence: world.next_seq,
            adapter_registry_epoch: 1,
            schema_epoch: 1,
            policy_epoch: 1,
            privacy_epoch: 1,
            residency_epoch: 1,
            state_root: sha256(b"corrupt"),
        },
        deltas: vec![DeltaOp::new(
            node_key("corrupt-1"),
            DeltaKind::Put,
            b"NOT-AN-FMNE-FRAME".to_vec(),
        )],
        witnesses: Vec::new(),
        cross_cell_refs: Vec::new(),
    };
    let next_mark = fmine_projection::mark::HighWaterMark {
        applied: world.next_seq + 1,
        head: sha256(b"fake-head"),
    };
    let apply_err = bad_store
        .apply(&bad_batch, &next_mark)
        .expect_err("corrupt payload must fail apply");
    assert_eq!(
        apply_err.to_refusal().code,
        RefusalCode::InputMissingOrUnreadable506.as_str()
    );
    assert_eq!(
        bad_store.stored_marks().expect("marks after"),
        marks_before,
        "failed apply must not advance high-water mark"
    );

    // Benchmark 100 warm iterations on 1,000-node DAG.
    let mut q1_ns = Vec::with_capacity(100);
    let mut q2_ns = Vec::with_capacity(100);
    let mut q3_ns = Vec::with_capacity(100);
    for _ in 0..100 {
        let t0 = Instant::now();
        let r1 = reopened
            .projector()
            .ancestors_within_availability_cut(
                "CELL-LINEAGE-BENCH",
                &world.sample_decision_id,
                60_000,
                world.final_seq,
            )
            .unwrap();
        q1_ns.push(t0.elapsed().as_nanos());
        assert_eq!(r1.digest, q1_final.digest);

        let t1 = Instant::now();
        let r2 = reopened
            .projector()
            .downstream_blast_radius(
                "CELL-LINEAGE-BENCH",
                &world.sample_source_id,
                world.final_seq,
            )
            .unwrap();
        q2_ns.push(t1.elapsed().as_nanos());
        assert!(!r2.affected.is_empty());

        let t2 = Instant::now();
        let r3 = reopened
            .projector()
            .lineage_as_of_seq(
                "CELL-LINEAGE-BENCH",
                &world.sample_decision_id,
                world.mid_seq,
            )
            .unwrap();
        q3_ns.push(t2.elapsed().as_nanos());
        assert_eq!(r3.subgraph_digest, q3_mid.subgraph_digest);
    }

    println!(
        "INT-FGDB-001 bench N=1000 ingest_ms={ingest_1000_ms:.2} reopen_ms={reopen_1000_ms:.2} \
         q1_p50_us={:.1} q1_p99_us={:.1} q2_p50_us={:.1} q2_p99_us={:.1} q3_p50_us={:.1} q3_p99_us={:.1} \
         q1_digest={} q3_mid_digest={}",
        percentile_us(&mut q1_ns, 50),
        percentile_us(&mut q1_ns, 99),
        percentile_us(&mut q2_ns, 50),
        percentile_us(&mut q2_ns, 99),
        percentile_us(&mut q3_ns, 50),
        percentile_us(&mut q3_ns, 99),
        q1_final.digest.to_hex(),
        q3_mid.subgraph_digest.to_hex(),
    );

    // -------------------------------------------------------------------------
    // 2. 5,000-node mining DAG scaling check
    // -------------------------------------------------------------------------
    let world5k = build_mining_lineage_world(2026126, 5_000);
    let db5k_path = tmp.join("lineage_5000.db");
    let t_in5 = Instant::now();
    let mut proj5 = Projection::open(LineageStore::open(&db5k_path).unwrap()).unwrap();
    proj5
        .catch_up_with(&world5k.ledger, "CELL-LINEAGE-BENCH")
        .unwrap();
    let ingest_5000_ms = t_in5.elapsed().as_secs_f64() * 1_000.0;
    assert_eq!(proj5.projector().node_count("CELL-LINEAGE-BENCH"), 5_001);

    let mut q1_5k = Vec::with_capacity(50);
    let mut q2_5k = Vec::with_capacity(50);
    let mut q3_5k = Vec::with_capacity(50);
    for _ in 0..50 {
        let t0 = Instant::now();
        let r1 = proj5
            .projector()
            .ancestors_within_availability_cut(
                "CELL-LINEAGE-BENCH",
                &world5k.sample_decision_id,
                60_000,
                world5k.final_seq,
            )
            .unwrap();
        q1_5k.push(t0.elapsed().as_nanos());
        assert_eq!(r1.violations.len(), 2);

        let t1 = Instant::now();
        let r2 = proj5
            .projector()
            .downstream_blast_radius(
                "CELL-LINEAGE-BENCH",
                &world5k.sample_source_id,
                world5k.final_seq,
            )
            .unwrap();
        q2_5k.push(t1.elapsed().as_nanos());
        assert!(!r2.affected.is_empty());

        let t2 = Instant::now();
        let r3 = proj5
            .projector()
            .lineage_as_of_seq(
                "CELL-LINEAGE-BENCH",
                &world5k.sample_decision_id,
                world5k.mid_seq,
            )
            .unwrap();
        q3_5k.push(t2.elapsed().as_nanos());
        assert!(!r3.nodes.contains_key("assay-late-99999"));
    }

    println!(
        "INT-FGDB-001 bench N=5000 ingest_ms={ingest_5000_ms:.2} \
         q1_p50_us={:.1} q1_p99_us={:.1} q2_p50_us={:.1} q2_p99_us={:.1} q3_p50_us={:.1} q3_p99_us={:.1}",
        percentile_us(&mut q1_5k, 50),
        percentile_us(&mut q1_5k, 99),
        percentile_us(&mut q2_5k, 50),
        percentile_us(&mut q2_5k, 99),
        percentile_us(&mut q3_5k, 50),
        percentile_us(&mut q3_5k, 99),
    );
}
