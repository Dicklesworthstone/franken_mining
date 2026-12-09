//! `GATE-STRATA-G5` = `GATE-HALL-02` (`BD-269`, `WP-16`, plan §13.8 & §22.5):
//! Independent QP replay from frozen `SnapshotTriple` (`evidence_cut`, `spec_hash`, `projection_receipt_hashes`)
//! wired live to `BD-240` regenerate-don't-store `8×8×8` Strata bricks (`regenerate_brick`,
//! `verify_brick_regeneration`, `brick_merkle_root`, `summarize_smu_ensemble`), `FMT-CAS-1`, `FMT-SEG-1`,
//! `FMT-CERT-1`, `replay_from_snapshot_triple`, and offline `fmine-verify` tamper checks (exit 8 / `FMINE-REF-505`).

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fmine_claim::Confidentiality;
use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor};
use fmine_core::cert::{Certificate, DeterminismClass, InputDigest};
use fmine_core::codec::{Decoder, Encoder};
use fmine_core::det;
use fmine_core::hash::{Digest32, blake3_hash, sha256};
use fmine_geostat::krige::Search;
use fmine_geostat::model::{Model, Ranges, Rotation, Shape, Structure};
use fmine_geostat::sim::{
    BrickCoord, BrickGridSpec, BrickRegenSpec, ConditioningPoint, GaussianMean, SmuSummary,
    SmuSummaryMeta, brick_merkle_root, regenerate_brick, strata_bg_partition,
    summarize_smu_ensemble, verify_brick_regeneration,
};
use fmine_geostat::{GeostatError, Qty};
use fmine_ledger::batch::GENESIS_PREV_HASH;
use fmine_ledger::l0::L0Ledger;
use fmine_ledger::segment::{SegmentReader, SegmentWriter};
use fmine_object::store::CasStore;
use fmine_reserves::ledger::{ReservesChange, ReservesRecord, commit};
use fmine_reserves::register::{
    ClassificationDecision, ClassificationLabel, CompetentPersonAct, CutoffSpec, DateYmd,
    DryTonnes, EstimateStatement, ExactQuantity, ExactRatio, Item22Treatment, MetalStage,
    MetalUnit, PointOfReference, ProcessInventoryInclusion, ProcessRoute, QpRelationship,
    ReserveClass, ResourceInclusion, SnapshotTriple, SourceKind, StatementKind, StatementRow,
};
use fmine_reserves::render::{
    DisclosureCode, OwnershipBasis, RenderLane, TableRenderSpec, TableRoundingRule,
    render_statement_table,
};
use fmine_reserves::replay::{QpReplayInput, replay_from_snapshot_triple};
use fmine_reserves::support_pack::{
    ClassificationSupportPack, DomainSupportMetrics, HeuristicPolicyTriple,
    SimulationHeuristicCheck, SupportPackLane, VariogramParticleProb,
};
use fmine_verify::checks::{
    VerifyError, verify_cas_root, verify_certificate_file, verify_segment_file,
};

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("fmine-g5-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).expect("mkdir");
        Self(p)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn encode_f64_frame(tag: [u8; 4], vals: &[f64]) -> Vec<u8> {
    let mut e = Encoder::new_frame(tag, 1);
    e.put_u64(vals.len() as u64);
    for &v in vals {
        e.put_u64(v.to_bits());
    }
    e.finish()
}

fn decode_f64_frame(bytes: &[u8], tag: [u8; 4]) -> Vec<f64> {
    let mut d = Decoder::open_frame(bytes, tag, 1, 1).expect("frame");
    let n = d.get_u64().expect("len") as usize;
    let out = (0..n)
        .map(|_| f64::from_bits(d.get_u64().expect("f64")))
        .collect();
    d.finish().expect("eof");
    out
}

fn decode_points(bytes: &[u8]) -> Vec<ConditioningPoint> {
    decode_f64_frame(bytes, *b"EVCT")
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| ConditioningPoint {
            pos_m: [c[0], c[1], c[2]].map(Qty::new),
            value: Qty::new(c[3]),
        })
        .collect()
}

fn build_regen_spec(spec_bytes: &[u8]) -> (BrickRegenSpec, u32, Vec<BrickCoord>) {
    let f = decode_f64_frame(spec_bytes, *b"BSPC");
    let (nugget, sill, range_m, n_real) = (f[0], f[1], f[2], f[3] as u32);
    let model = Model::new(
        Qty::new(nugget),
        vec![Structure {
            shape: Shape::Spherical,
            sill: Qty::new(sill),
            ranges: Ranges {
                major_m: Qty::new(range_m),
                semi_m: Qty::new(range_m),
                minor_m: Qty::new(range_m * 0.5),
            },
            rotation: Rotation::NONE,
        }],
    )
    .expect("model");
    let search = Search {
        radii: Ranges {
            major_m: Qty::new(120.0),
            semi_m: Qty::new(120.0),
            minor_m: Qty::new(60.0),
        },
        rotation: Rotation::NONE,
        min_samples: 0,
        max_samples: 12,
    };
    let grid = BrickGridSpec::new([0.0; 3].map(Qty::new), [5.0; 3].map(Qty::new)).expect("grid");
    let coords: Vec<BrickCoord> = [(0, 0), (1, 0), (0, 1), (1, 1)]
        .into_iter()
        .map(|(x, y)| BrickCoord::new(x, y, 0).expect("coord"))
        .collect();
    let spec = BrickRegenSpec {
        spec_hash: blake3_hash(spec_bytes),
        seed_root: 0x6A7E_5765,
        partition: strata_bg_partition(),
        domain: 0,
        var_group: 1,
        model,
        n_lines: 32,
        search,
        prior_mean: GaussianMean(Qty::new(0.0)),
        grid,
    };
    (spec, n_real, coords)
}

/// Regenerate all 4 bricks × 8 realizations (16,384 nodes), verify each via G-STRATA-5, and seal a canonical receipt.
fn compute_projection(spec_bytes: &[u8], ev_bytes: &[u8]) -> (Vec<u8>, SmuSummary, i64, i64) {
    let (spec, n_real, coords) = build_regen_spec(spec_bytes);
    let pts = decode_points(ev_bytes);
    let mut enc = Encoder::new_frame(*b"PRCP", 1);
    let (mut anchor_grades, mut ore_t, mut metal_g) = (Vec::new(), 0.0_f64, 0.0_f64);
    for r in 0..n_real {
        let mut r_bricks = Vec::with_capacity(coords.len());
        for &c in &coords {
            let b = regenerate_brick(&spec, r, c, &pts).expect("regen brick");
            verify_brick_regeneration(b.digest, &b).expect("G-STRATA-5 self-check");
            if c.bx == 0 && c.by == 0 {
                anchor_grades.push(Qty::new(1.85 * det::exp(0.45 * b.values[0].value())));
            }
            for &y in &b.values {
                let g = 1.85 * det::exp(0.45 * y.value());
                if g >= 1.17 {
                    ore_t += 500.0;
                    metal_g += 500.0 * g;
                }
            }
            enc.put_fixed(&b.digest.0);
            r_bricks.push((c, b.digest));
        }
        enc.put_fixed(&brick_merkle_root(&r_bricks).0);
    }
    let smu = summarize_smu_ensemble(
        &anchor_grades,
        &SmuSummaryMeta {
            cutoffs: [0.5, 1.17, 2.0, 3.0].map(Qty::new),
            distance_to_data_m: Qty::new(12.5),
            domain_probs: [1.0, 0.0, 0.0, 0.0].map(Qty::new),
            domain_ids: [1, 0, 0, 0],
            soft_contact: false,
        },
    )
    .expect("SMU summary");
    let mean_t = (ore_t / f64::from(n_real)).round() as i64;
    let mean_oz = ((metal_g / f64::from(n_real)) / 31.103_476_8).round() as i64;
    enc.put_u32(smu.e_type.to_bits());
    enc.put_u32(smu.p50_metal.to_bits());
    enc.put_i64(mean_t);
    enc.put_i64(mean_oz);
    (enc.finish(), smu, mean_t, mean_oz)
}

#[test]
fn test_gate_strata_g5_independent_qp_brick_regeneration_and_snapshot_triple_replay() {
    let tmp = TempDir::new("e2e");
    let (cas_dir, inputs_dir) = (tmp.path().join("cas"), tmp.path().join("inputs"));
    fs::create_dir_all(&inputs_dir).expect("mkdir inputs");

    // 1. Producer freezes conditioning drillholes (evidence_cut) + BeliefSpec + regenerated brick receipt in FMT-CAS-1.
    let ev_bytes = encode_f64_frame(
        *b"EVCT",
        &[
            12.0, 12.0, 10.0, 0.40, 52.0, 14.0, 10.0, 0.25, 15.0, 54.0, 12.0, 0.65, 58.0, 56.0,
            12.0, -0.15,
        ],
    );
    let spec_bytes = encode_f64_frame(*b"BSPC", &[0.10, 0.90, 45.0, 8.0]);
    let (rec_bytes, prod_smu, ore_t, metal_oz) = compute_projection(&spec_bytes, &ev_bytes);
    assert!(ore_t > 0 && metal_oz > 0);

    let cas = CasStore::open(&cas_dir).expect("open cas");
    let ev_m = cas
        .put_bytes("application/octet-stream", &ev_bytes, 8192)
        .expect("ev");
    let sp_m = cas
        .put_bytes("application/octet-stream", &spec_bytes, 8192)
        .expect("spec");
    let rc_m = cas
        .put_bytes("application/octet-stream", &rec_bytes, 8192)
        .expect("rec");

    // 2. Commit CompetentPersonAct + EstimateStatement anchored to SnapshotTriple into FMT-SEG-1 + FMT-CERT-1.
    let d_eff = DateYmd::new(2025, 12, 31).expect("date");
    let cp_act = CompetentPersonAct {
        act_id: "CPA-G5-2026".into(),
        person_ref: "QP-G5-AUDITOR".into(),
        rpo_membership: "FAusIMM #9901".into(),
        relevant_experience_doc: "DOC-G5-9901".into(),
        scope_deposit_id: "strata_g5_syn".into(),
        decisions: vec![ClassificationDecision {
            domain: "DOM-01".into(),
            assigned_class: ClassificationLabel::Reserve(ReserveClass::Proved),
            rationale: "Regenerated brick ensemble supports Proved".into(),
            support_pack_ref: "SPK-G5-2026".into(),
        }],
        support_pack_ref: "SPK-G5-2026".into(),
        signature_digest: blake3_hash(b"sig:qp-g5"),
        date: DateYmd::new(2026, 2, 27).expect("date"),
    };
    let stmt = EstimateStatement {
        statement_id: "STMT-G5-2026".into(),
        deposit_id: "strata_g5_syn".into(),
        effective_date: d_eff,
        kind: StatementKind::Reserve,
        snapshot: SnapshotTriple {
            evidence_cut: blake3_hash(&ev_bytes),
            spec_hash: blake3_hash(&spec_bytes),
            projection_receipt_hashes: vec![blake3_hash(&rec_bytes)],
        },
        process_inventory: ProcessInventoryInclusion::Excluded,
        price_deck_ref: "DECK-AU-1500".into(),
        cutoffs: vec![CutoffSpec {
            domain: "DOM-01".into(),
            metal: "Au".into(),
            value: ExactRatio::new(117, 100).expect("cog"),
            unit: "g/t".into(),
            basis_note: "Regenerated SMU cut-off".into(),
        }],
        ownership_share: ExactRatio::new(100, 100).expect("100%"),
        resource_inclusion: ResourceInclusion::Inclusive,
        qp_relationship: QpRelationship::Independent,
        item22: Item22Treatment::Included,
        rows: vec![StatementRow {
            row_id: "ROW-DOM01".into(),
            domain: "DOM-01".into(),
            source: SourceKind::InSituOpenPit,
            route: Some(ProcessRoute::FlotationPox),
            point_of_reference: PointOfReference::RomAtCrusher,
            metal_stage: MetalStage::Contained,
            tonnes: Some(DryTonnes::new(ExactRatio::from_i64(ore_t)).expect("t")),
            class: ClassificationLabel::Reserve(ReserveClass::Proved),
            metal: "Au".into(),
            metal_qty: ExactQuantity::new(ExactRatio::from_i64(metal_oz), MetalUnit::TroyOz),
            co_metals: Vec::new(),
        }],
        cp_acts: vec![cp_act.act_id.clone()],
        mnpi: Confidentiality::public(),
        supersedes: None,
    };

    let mut ledger = L0Ledger::new();
    let lease = ledger.create_cell("cell-g5", "producer").expect("cell");
    commit(
        &mut ledger,
        &lease,
        &[
            ReservesChange::Put(ReservesRecord::CompetentPersonAct(cp_act.clone())),
            ReservesChange::Put(ReservesRecord::EstimateStatement(stmt.clone())),
        ],
    )
    .expect("commit");
    let seg_path = inputs_dir.join("g5_reserves.fseg");
    let mut w =
        SegmentWriter::create(&seg_path, "cell-g5", 0, GENESIS_PREV_HASH, Vec::new()).expect("seg");
    for b in ledger.batches("cell-g5").expect("batches") {
        w.append(b).expect("append");
    }
    let footer = w.seal().expect("seal");

    let render_spec = TableRenderSpec {
        code: DisclosureCode::Ni43101Current,
        lane: RenderLane::Public,
        ownership_basis: OwnershipBasis::Project100,
        contains_internal_sensitivity: false,
        metals: vec![("Au".into(), MetalUnit::TroyOz)],
        rounding: TableRoundingRule::pueblo_viejo_2026(),
    };
    let expected_table = render_statement_table(
        &stmt,
        &BTreeMap::from([(cp_act.act_id.clone(), cp_act)]),
        &render_spec,
    )
    .expect("table");
    let support_pack = ClassificationSupportPack {
        pack_id: "SPK-G5-2026".into(),
        deposit_id: "strata_g5_syn".into(),
        as_of_date: DateYmd::new(2026, 2, 27).expect("date"),
        data_verification_ref: "DVI-G5-2026".into(),
        data_verification_digest: blake3_hash(b"bd269:dvi"),
        volumes: vec![DomainSupportMetrics {
            volume_id: "VOL-G5-01".into(),
            domain_id: "DOM-01".into(),
            kriging_efficiency: ExactRatio::new(82, 100).expect("ke"),
            slope_of_regression: ExactRatio::new(92, 100).expect("sor"),
            drill_spacing_m: ExactRatio::from_i64(25),
            variogram_range_m: ExactRatio::from_i64(45),
            distance_to_data_m: ExactRatio::from_i64(13),
            extrapolated: false,
            internal_working_tag: None,
            simulation_checks: vec![SimulationHeuristicCheck {
                policy: HeuristicPolicyTriple::standard_quarterly_15_90().expect("q15"),
                production_volume_tonnes: ExactRatio::from_i64(1_000_000),
                ensemble_probability: ExactRatio::new(940, 1000).expect("p"),
                particle_sensitivity: vec![VariogramParticleProb {
                    particle_id: "P-G5".into(),
                    mean_smu_correlation: ExactRatio::new(20, 1000).expect("rho"),
                    probability_within_tol: ExactRatio::new(940, 1000).expect("p"),
                }],
            }],
            hypothesis_shares: Vec::new(),
            reconciliation_record: Vec::new(),
        }],
        tenure_flags: Vec::new(),
    };
    let expected_pack = support_pack
        .render(SupportPackLane::PublicMethodology)
        .expect("pack");
    let seg_bytes = fs::read(&seg_path).expect("seg bytes");
    let cert = Certificate::build(
        "gate_strata_g5_qp_replay",
        "bd-269",
        DeterminismClass::BitwisePortable,
        0,
        vec![InputDigest::new(
            "ledger_segment",
            "g5_reserves.fseg",
            sha256(&seg_bytes),
        )],
        expected_table.digest,
        Some(LedgerAnchor {
            format_version: FMT_ANCHOR_V1,
            cell_id: "cell-g5".into(),
            ledger_epoch: 1,
            commit_sequence: 1,
            adapter_registry_epoch: 1,
            schema_epoch: 1,
            policy_epoch: 1,
            privacy_epoch: 1,
            residency_epoch: 1,
            state_root: footer.head_hash,
        }),
    )
    .expect("build cert");
    let cert_path = tmp.path().join("g5_replay.fcert");
    fs::write(&cert_path, cert.to_bytes().expect("cert bytes")).expect("write cert");

    // 3. INDEPENDENT QP AUDITOR REPLAY from verified offline CAS + FMT-SEG-1 + FMT-CERT-1 (timed << 1 day).
    let t0 = Instant::now();
    for root in [ev_m.root_digest, sp_m.root_digest, rc_m.root_digest] {
        verify_cas_root(&cas_dir, &root).expect("offline verify_cas_root");
    }
    assert_eq!(
        verify_segment_file(&seg_path)
            .expect("verify seg")
            .record_count,
        1
    );
    assert_eq!(
        verify_certificate_file(&cert_path, Some(&inputs_dir))
            .expect("verify cert")
            .certificate_digest,
        cert.certificate_digest
    );

    let (ev_cas, sp_cas, rc_cas) = (
        cas.read_object(&ev_m.root_digest).expect("read ev"),
        cas.read_object(&sp_m.root_digest).expect("read spec"),
        cas.read_object(&rc_m.root_digest).expect("read rec"),
    );
    let (aud_rec, aud_smu, aud_t, aud_oz) = compute_projection(&sp_cas, &ev_cas);
    assert_eq!(
        (aud_rec, aud_smu, aud_t, aud_oz),
        (rc_cas.clone(), prod_smu, ore_t, metal_oz)
    );

    let seg_reader = SegmentReader::open(&seg_path).expect("open seg");
    let stmt_digest: Digest32 = stmt.content_digest().expect("stmt digest");
    let make_input = |rec_payload: Vec<u8>| QpReplayInput {
        cell_id: "cell-g5".into(),
        statement_id: "STMT-G5-2026".into(),
        evidence_cut_payload: ev_cas.clone(),
        spec_payload: sp_cas.clone(),
        projection_receipt_payloads: vec![rec_payload],
        render_spec: render_spec.clone(),
        support_pack: support_pack.clone(),
        support_pack_lane: SupportPackLane::PublicMethodology,
        expected_ledger_head: Some(footer.head_hash),
        expected_statement_digest: stmt_digest,
        expected_table_digest: expected_table.digest,
        expected_support_pack_digest: expected_pack.digest,
    };
    let report = replay_from_snapshot_triple(&seg_reader.batches, &make_input(rc_cas.clone()))
        .expect("QP replay");
    assert!(t0.elapsed() < Duration::from_secs(60));
    assert!(!report.reserve_disclosure_claim());

    // 4. Three independent tamper controls: brick 1-ULP tamper, receipt 1-bit tamper, CAS chunk tamper -> FMINE-REF-505 / exit 8.
    let (regen_spec, _, coords) = build_regen_spec(&sp_cas);
    let mut bad_brick =
        regenerate_brick(&regen_spec, 0, coords[0], &decode_points(&ev_cas)).expect("brick");
    let good_digest = bad_brick.digest;
    bad_brick.values[0] = Qty::new(f64::from_bits(bad_brick.values[0].value().to_bits() ^ 1));
    let b_err = verify_brick_regeneration(good_digest, &bad_brick).expect_err("G-STRATA-5 tamper");
    assert!(
        matches!(b_err, GeostatError::DigestMismatch { .. })
            && b_err.to_refusal().code == "FMINE-REF-505"
    );

    let mut bad_rec = rc_cas;
    bad_rec[12] ^= 0x01;
    assert_eq!(
        replay_from_snapshot_triple(&seg_reader.batches, &make_input(bad_rec))
            .expect_err("receipt tamper")
            .to_refusal()
            .code,
        "FMINE-REF-505"
    );

    let hx = rc_m.chunks[0].sha256.to_hex();
    let chunk_path = cas_dir
        .join("chunks")
        .join(&hx[..2])
        .join(format!("{hx}.chunk"));
    let mut cbytes = fs::read(&chunk_path).expect("chunk");
    cbytes[0] ^= 0xFF;
    fs::write(&chunk_path, &cbytes).expect("corrupt chunk");
    let cas_err = verify_cas_root(&cas_dir, &rc_m.root_digest).unwrap_err();
    assert!(matches!(cas_err, VerifyError::Tamper { .. }) && cas_err.exit_code() == 8);
}
