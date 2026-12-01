//! `GATE-REPORT-01` (`BD-265`, `WP-13`, plan §30.5 & §39):
//! Board-pack report regenerates byte-identically from persisted `FMT-ANCHOR-1`, `FMT-CERT-1`, and
//! `FMT-PCERT-1`, enforcing `INV-002` false authority flags, G-EXEC suppression, `INV-007` MNPI
//! clearance walls, and fail-closed tamper detection (`FMINE-REF-505` / exit 8).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

use fmine_claim::render::{ClaimRenderInput, FlipMarginSummary};
use fmine_claim::{
    AdditivityClass, Claim, Confidentiality, LabelRegistry, Representation, SpatialSupport, UuTerm,
};
use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor, SourceAnchor};
use fmine_core::cert::{Certificate, DeterminismClass, InputDigest};
use fmine_core::hash::{Digest32, blake3_hash, sha256};
use fmine_core::plan_cert::{PlanCalibrationStatus, PlanHorizon};
use fmine_evidence::color::ValidityDomain;
use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState, KuKind};
use fmine_ledger::batch::{DeltaBatch, DeltaKind, DeltaOp, FMT_LEDGER_V1, GENESIS_PREV_HASH};
use fmine_ledger::segment::SegmentWriter;
use fmine_optimize::pitflow::{ClosureProblem, solve};
use fmine_optimize::plan_cert::{PlanCertMetadata, certify_ultimate_pit};
use fmine_report::{
    REPORT_NO_CLAIM_BANNER, ReportAnchorRef, ReportCertificateRef, ReportClaimEntry, ReportSection,
    ReportSpec, render_report, render_report_metadata_json, verify_rendered_report,
};
use fmine_verify::checks::{
    VerifyError, verify_certificate_file, verify_plan_cert_file, verify_segment_file,
};

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("fmine-rep01-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");
        Self(dir)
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

fn make_anchor(seq: u64, state_root: Digest32) -> LedgerAnchor {
    LedgerAnchor {
        format_version: FMT_ANCHOR_V1,
        cell_id: "CELL-BOARD-PACK-PUBLIC".into(),
        ledger_epoch: 1,
        commit_sequence: seq,
        adapter_registry_epoch: 1,
        schema_epoch: 1,
        policy_epoch: 1,
        privacy_epoch: 1,
        residency_epoch: 1,
        state_root,
    }
}

fn build_board_pack_claims(src: &SourceAnchor) -> Vec<ReportClaimEntry> {
    let pub_c = Confidentiality::public();
    let aisc = Claim::new(
        "bullion.aisc_co_product_usd_per_oz",
        1_468.50_f64,
        "1468.50",
        Representation::Interval {
            lo: 1_465.00,
            hi: 1_472.00,
        },
        SpatialSupport::PeriodAggregate,
        AdditivityClass::IntensiveWeighted,
        EvidenceClass::Measured,
        EpistemicStatus::KnownKnown,
        KnowledgeState::Known,
        pub_c.clone(),
        vec![],
        vec![],
        vec![src.clone()],
    )
    .with_regime(
        ValidityDomain::unconstrained().with("aisc_usd_per_oz", 1_400.0, 1_550.0),
        "fa-synthetic-book-q2",
    );
    let flip = FlipMarginSummary {
        driver: "gold_price_usd_per_oz".into(),
        threshold_text: "$2,850/oz".into(),
        margin_text: "+$410/oz".into(),
        plain_sentence: "the conclusion reverses if gold falls below $2,850/oz".into(),
    };
    let npv = Claim::new(
        "helm.expansion_npv_delta_usd_m",
        385.0_f64,
        "385",
        Representation::Quantiles {
            p10: 190.0,
            p50: 385.0,
            p90: 615.0,
        },
        SpatialSupport::PeriodAggregate,
        AdditivityClass::ExtensiveAdditive,
        EvidenceClass::ModelledCalibrated,
        EpistemicStatus::KnownUnknown(KuKind::Parametric),
        KnowledgeState::Estimated,
        pub_c.clone(),
        vec![UuTerm {
            scenario_id: "UU-PERMIT-DELAY".into(),
            description: "12-month EIA permitting slip".into(),
            downside_exposure_usd_m: 62.0,
            trigger_indicator: "EIA decision date > Q4".into(),
        }],
        vec![],
        vec![src.clone()],
    );
    let unknown = Claim::new(
        "freeboard.tsf_pore_pressure_margin",
        12_345.0_f64,
        "12345",
        Representation::Deterministic,
        SpatialSupport::PointCore,
        AdditivityClass::NonAdditive,
        EvidenceClass::Assumed,
        EpistemicStatus::UnmodelledBudget,
        KnowledgeState::Unknown,
        pub_c.clone(),
        vec![],
        vec![],
        vec![src.clone()],
    );
    vec![
        ReportClaimEntry::from_claim(
            &ClaimRenderInput {
                claim: &aisc,
                value_range_text: "1,465.00–1,472.00",
                unit: "$/oz sold (attributable)",
                calibration_summary: Some("reconciled to $0.01/oz against FA book"),
                flip_margin: None,
            },
            &pub_c,
        )
        .expect("aisc row"),
        ReportClaimEntry::from_claim(
            &ClaimRenderInput {
                claim: &npv,
                value_range_text: "190–615 (p50: 385)",
                unit: "USD M",
                calibration_summary: Some("inside its 80% range in 16 of 20 periods"),
                flip_margin: Some(&flip),
            },
            &pub_c,
        )
        .expect("npv row"),
        ReportClaimEntry::from_claim(
            &ClaimRenderInput {
                claim: &unknown,
                value_range_text: "12345",
                unit: "kPa",
                calibration_summary: None,
                flip_margin: None,
            },
            &pub_c,
        )
        .expect("unknown row"),
    ]
}

fn assemble_spec(
    anchor: &LedgerAnchor,
    anchor_sha: &str,
    run_digest: &str,
    plan_digest: &str,
    mut entries: Vec<ReportClaimEntry>,
    reverse_inputs: bool,
) -> ReportSpec {
    let mut anchors = vec![
        ReportAnchorRef {
            label: "ledger-anchor-board-pack".into(),
            anchor_id: format!("anc_{}_seq{}", anchor.cell_id, anchor.commit_sequence),
            sha256_hex: anchor_sha.into(),
            locator: format!(
                "FMT-ANCHOR-1:epoch={}:seq={}:root={}",
                anchor.ledger_epoch,
                anchor.commit_sequence,
                anchor.state_root.to_hex()
            ),
        },
        ReportAnchorRef {
            label: "public-minestats-source".into(),
            anchor_id: "anc_public_minestats_2026q2".into(),
            sha256_hex: sha256(b"synthetic-public-minestats-2026q2").to_hex(),
            locator: "2026Q2:Gold AISC!L14".into(),
        },
    ];
    let mut certificates = vec![
        ReportCertificateRef {
            label: "bullion-assurance".into(),
            cert_id: "FMT-CERT-1".into(),
            digest_hex: run_digest.into(),
            determinism_class: "BitwisePortable".into(),
        },
        ReportCertificateRef {
            label: "pushback-plan-cert".into(),
            cert_id: "FMT-PCERT-1".into(),
            digest_hex: plan_digest.into(),
            determinism_class: "BitwisePortable".into(),
        },
    ];
    if reverse_inputs {
        anchors.reverse();
        certificates.reverse();
        entries.reverse();
    }
    ReportSpec {
        title: "Quarterly Board Pack — Public Lane Assurance & Capital Summary".into(),
        subtitle: Some("Anchored deterministic regeneration check (GATE-REPORT-01)".into()),
        lane_label: "public-synthetic-demo".into(),
        issuer_disclaimer: Some(
            "Synthetic demonstration fixture; no affiliation with any issuer is implied.".into(),
        ),
        reader_clearance: Confidentiality::public(),
        anchors,
        certificates,
        sections: vec![ReportSection {
            heading: "Capital & Unit-Cost Evidence".into(),
            summary: "Anchored claims compiled from verified Bullion and Pushback certificates."
                .into(),
            entries,
            notes: vec![
                "All numeric claims cite persisted ledger anchors and sealed certificates.".into(),
            ],
        }],
    }
}

#[test]
fn test_gate_report_01_board_pack_regenerates_byte_identically_from_anchor() {
    let tmp = TempDir::new("regen");
    let seg_path = tmp.path().join("board_pack.fseg");
    let mut writer = SegmentWriter::create(
        &seg_path,
        "CELL-BOARD-PACK-PUBLIC",
        0,
        GENESIS_PREV_HASH,
        Vec::new(),
    )
    .expect("create seg");
    let batch = DeltaBatch {
        format_version: FMT_LEDGER_V1,
        cell_id: "CELL-BOARD-PACK-PUBLIC".into(),
        epoch: 1,
        seq: 0,
        prev_hash: GENESIS_PREV_HASH,
        anchor: make_anchor(0, GENESIS_PREV_HASH),
        deltas: vec![DeltaOp::new(
            "board_pack/2026Q2/aisc_claim",
            DeltaKind::Put,
            b"1468.50 USD/oz attributable".to_vec(),
        )],
        witnesses: Vec::new(),
        cross_cell_refs: Vec::new(),
    };
    let batch_hash = writer.append(&batch).expect("append");
    let _footer = writer.seal().expect("seal");
    assert_eq!(
        verify_segment_file(&seg_path)
            .expect("verify seg")
            .record_count,
        1
    );

    let anchor = make_anchor(1, batch_hash);
    let anchor_bytes = anchor.to_bytes();
    let anchor_path = tmp.path().join("board_pack.anchor");
    fs::write(&anchor_path, &anchor_bytes).expect("write anchor");

    let inputs_dir = tmp.path().join("inputs");
    fs::create_dir_all(&inputs_dir).expect("mkdir inputs");
    let wb_bytes = b"synthetic-public-minestats-2026q2";
    fs::write(inputs_dir.join("minestats_2026q2.csv"), wb_bytes).expect("write input");
    let input_dig = InputDigest::new("minestats", "minestats_2026q2.csv", sha256(wb_bytes));

    let run_cert = Certificate::build(
        "board_pack_bullion_assure",
        "bd-265-gate",
        DeterminismClass::BitwisePortable,
        42,
        vec![input_dig.clone()],
        sha256(b"board-pack-metrics-out"),
        Some(anchor.clone()),
    )
    .expect("build cert");
    let run_cert_path = tmp.path().join("bullion.fcert");
    fs::write(&run_cert_path, run_cert.to_bytes().expect("fcert")).expect("write fcert");
    assert_eq!(
        verify_certificate_file(&run_cert_path, Some(&inputs_dir))
            .expect("verify cert")
            .certificate_digest,
        run_cert.certificate_digest
    );

    let pit_prob =
        ClosureProblem::from_requirements(vec![-300, 900], &[vec![], vec![0]]).expect("closure");
    let pit_sol = solve(&pit_prob).expect("solve");
    let plan_meta = PlanCertMetadata {
        plan_id: "board-pack-pit-v1".into(),
        horizon: PlanHorizon::Strategic,
        code_revision: "bd-265-gate".into(),
        opt_set_id: "board-pack-base".into(),
        currency_code: "USD".into(),
        value_scale_denominator: 100,
        saa: None,
        vss: None,
        calibration: PlanCalibrationStatus::Calibrated {
            ledger_ref: "touchstone-q2".into(),
            n_resolved: 16,
            cov80_bps: 8_000,
            bias_bps: 0,
        },
        inputs: vec![input_dig],
        extra_refusal_codes: vec![],
    };
    let plan_cert = certify_ultimate_pit(&plan_meta, &pit_prob, &pit_sol).expect("pcert");
    let plan_cert_path = tmp.path().join("plan.pcert");
    fs::write(&plan_cert_path, plan_cert.to_bytes().expect("pcert")).expect("write pcert");
    assert_eq!(
        verify_plan_cert_file(&plan_cert_path, Some(&inputs_dir))
            .expect("verify pcert")
            .certificate_digest,
        plan_cert.certificate_digest
    );

    let src_anchor = SourceAnchor::new(
        "minestats_2026q2.csv",
        sha256(wb_bytes).0,
        "2026Q2:Gold AISC!L14",
    );
    let report_initial = render_report(&assemble_spec(
        &anchor,
        &sha256(&anchor_bytes).to_hex(),
        &run_cert.certificate_digest.to_hex(),
        &plan_cert.certificate_digest.to_hex(),
        build_board_pack_claims(&src_anchor),
        false,
    ))
    .expect("render");
    verify_rendered_report(&report_initial).expect("verify report");
    let md_path = tmp.path().join("board_pack.md");
    fs::write(&md_path, report_initial.markdown.as_bytes()).expect("write md");

    // Reload persisted anchor + certificates and regenerate in canonical and reversed order.
    let rel_bytes = fs::read(&anchor_path).expect("read anchor");
    let rel_anchor = LedgerAnchor::from_bytes(&rel_bytes).expect("decode anchor");
    assert_eq!(rel_anchor, anchor);
    let rel_sha = sha256(&rel_bytes).to_hex();
    let rel_cert = verify_certificate_file(&run_cert_path, Some(&inputs_dir)).expect("rel cert");
    let rel_pcert = verify_plan_cert_file(&plan_cert_path, Some(&inputs_dir)).expect("rel pcert");
    for reverse in [false, true] {
        let regen = render_report(&assemble_spec(
            &rel_anchor,
            &rel_sha,
            &rel_cert.certificate_digest.to_hex(),
            &rel_pcert.certificate_digest.to_hex(),
            build_board_pack_claims(&src_anchor),
            reverse,
        ))
        .expect("regen");
        verify_rendered_report(&regen).expect("verify regen");
        assert_eq!(
            regen.markdown.as_bytes(),
            fs::read(&md_path).expect("md").as_slice()
        );
        assert_eq!(regen.markdown_sha256, report_initial.markdown_sha256);
        assert_eq!(regen.markdown_blake3, report_initial.markdown_blake3);
        assert_eq!(
            regen.canonical_inputs_digest,
            report_initial.canonical_inputs_digest
        );
    }

    // INV-002 false flags, banner, G-EXEC suppression, JSON metadata, and tamper checks.
    assert!(
        !report_initial.authority_flags.reserve_disclosure_claim()
            && !report_initial.authority_flags.execution_authorized()
            && !report_initial.authority_flags.geotechnical_signoff()
            && !report_initial.authority_flags.regulatory_compliance_claim()
    );
    assert!(report_initial.markdown.contains(REPORT_NO_CLAIM_BANNER));
    assert_eq!(
        (
            report_initial.claim_count,
            report_initial.suppressed_claim_count
        ),
        (3, 1)
    );
    assert!(!report_initial.markdown.contains("12345"));
    let meta_json = render_report_metadata_json(&report_initial);
    for flag in [
        "\"reserve_disclosure_claim\":false",
        "\"execution_authorized\":false",
        "\"geotechnical_signoff\":false",
        "\"regulatory_compliance_claim\":false",
    ] {
        assert!(meta_json.contains(flag));
    }

    let mut bad_report = report_initial;
    bad_report.markdown.push(' ');
    assert_eq!(
        verify_rendered_report(&bad_report).unwrap_err().code,
        "FMINE-REF-505"
    );

    let mut bad_cert = fs::read(&run_cert_path).expect("fcert");
    let mid = bad_cert.len() / 2;
    bad_cert[mid] ^= 0x80;
    let bad_path = tmp.path().join("bullion_tampered.fcert");
    fs::write(&bad_path, &bad_cert).expect("write bad");
    let cert_err = verify_certificate_file(&bad_path, None).unwrap_err();
    assert!(matches!(cert_err, VerifyError::Tamper { .. }) && cert_err.exit_code() == 8);
}

#[test]
fn test_gate_report_01_refuses_mnpi_leak_into_public_board_pack() {
    let src = SourceAnchor::new(
        "embargoed_drill_results.csv",
        sha256(b"embargoed-mnpi").0,
        "Drill!B4",
    );
    let reg = LabelRegistry::new([], ["W-insider-2026q3"]).expect("wall reg");
    let mnpi_c = Confidentiality::mnpi(reg.wall("W-insider-2026q3").expect("wall"));
    let mnpi_claim = Claim::new(
        "lodestar.embargoed_intercept_gt",
        42.5_f64,
        "42.5",
        Representation::Deterministic,
        SpatialSupport::PointCore,
        AdditivityClass::NonAdditive,
        EvidenceClass::Measured,
        EpistemicStatus::KnownKnown,
        KnowledgeState::Known,
        mnpi_c.clone(),
        vec![],
        vec![],
        vec![src],
    );
    let mnpi_entry = ReportClaimEntry::from_claim(
        &ClaimRenderInput {
            claim: &mnpi_claim,
            value_range_text: "42.5",
            unit: "g/t Au",
            calibration_summary: None,
            flip_margin: None,
        },
        &mnpi_c,
    )
    .expect("mnpi row");
    let spec = ReportSpec {
        title: "Public Board Pack".into(),
        subtitle: None,
        lane_label: "public".into(),
        issuer_disclaimer: None,
        reader_clearance: Confidentiality::public(),
        anchors: vec![ReportAnchorRef {
            label: "anchor-1".into(),
            anchor_id: "anc_1".into(),
            sha256_hex: blake3_hash(b"anc-1").to_hex(),
            locator: "Cell!A1".into(),
        }],
        certificates: vec![ReportCertificateRef {
            label: "cert-1".into(),
            cert_id: "FMT-CERT-1".into(),
            digest_hex: blake3_hash(b"cert-1").to_hex(),
            determinism_class: "Exact".into(),
        }],
        sections: vec![ReportSection {
            heading: "Leak Attempt".into(),
            summary: String::new(),
            entries: vec![mnpi_entry],
            notes: vec![],
        }],
    };
    assert_eq!(
        render_report(&spec)
            .expect_err("INV-007 refuse MNPI leak")
            .code,
        "FMINE-REF-301"
    );
}
