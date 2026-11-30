//! `GATE-REPORT-01` (`BD-265`, `WP-13`, plan §30.5 & §39):
//! Board-pack report regenerates byte-identically from its persisted ledger anchor (`FMT-ANCHOR-1`)
//! and sealed certificates (`FMT-CERT-1` + `FMT-PCERT-1`), enforces `INV-002` non-authority flags,
//! G-EXEC numeric suppression (`§7.2`), `INV-007` MNPI clearance walls, and fail-closed tamper
//! detection (`FMINE-REF-505` / exit 8) via `fmine-verify`.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

use fmine_claim::render::{ClaimRenderInput, FlipMarginSummary};
use fmine_claim::{
    AdditivityClass, Claim, Confidentiality, LabelRegistry, Representation, SpatialSupport, UuTerm,
};
use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor, SourceAnchor};
use fmine_core::cert::{Certificate, DeterminismClass, InputDigest};
use fmine_core::hash::{blake3_hash, sha256};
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
        let dir = std::env::temp_dir().join(format!(
            "fmine-verify-gate-report-01-{tag}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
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

fn build_board_pack_claims(src_anchor: &SourceAnchor) -> Vec<ReportClaimEntry> {
    let aisc_claim = Claim::new(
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
        Confidentiality::public(),
        Vec::new(),
        Vec::new(),
        vec![src_anchor.clone()],
    )
    .with_regime(
        ValidityDomain::unconstrained().with("aisc_usd_per_oz", 1_400.0, 1_550.0),
        "fa-synthetic-book-q2",
    );

    let flip = FlipMarginSummary {
        driver: "gold_price_usd_per_oz".to_string(),
        threshold_text: "$2,850/oz".to_string(),
        margin_text: "+$410/oz".to_string(),
        plain_sentence: "the conclusion reverses if gold falls below $2,850/oz".to_string(),
    };

    let npv_claim = Claim::new(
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
        Confidentiality::public(),
        vec![UuTerm {
            scenario_id: "UU-PERMIT-DELAY".to_string(),
            description: "12-month EIA permitting slip".to_string(),
            downside_exposure_usd_m: 62.0,
            trigger_indicator: "EIA decision date > Q4".to_string(),
        }],
        Vec::new(),
        vec![src_anchor.clone()],
    );

    // Unknown claim MUST be numerically suppressed under G-EXEC (§7.2).
    let unknown_claim = Claim::new(
        "freeboard.tsf_pore_pressure_margin",
        12_345.0_f64,
        "12345",
        Representation::Deterministic,
        SpatialSupport::PointCore,
        AdditivityClass::NonAdditive,
        EvidenceClass::Assumed,
        EpistemicStatus::UnmodelledBudget,
        KnowledgeState::Unknown,
        Confidentiality::public(),
        Vec::new(),
        Vec::new(),
        vec![src_anchor.clone()],
    );

    let reader = Confidentiality::public();
    vec![
        ReportClaimEntry::from_claim(
            &ClaimRenderInput {
                claim: &aisc_claim,
                value_range_text: "1,465.00–1,472.00",
                unit: "$/oz sold (attributable)",
                calibration_summary: Some("reconciled to $0.01/oz against FA book"),
                flip_margin: None,
            },
            &reader,
        )
        .expect("build AISC row"),
        ReportClaimEntry::from_claim(
            &ClaimRenderInput {
                claim: &npv_claim,
                value_range_text: "190–615 (p50: 385)",
                unit: "USD M",
                calibration_summary: Some("inside its 80% range in 16 of 20 periods"),
                flip_margin: Some(&flip),
            },
            &reader,
        )
        .expect("build NPV row"),
        ReportClaimEntry::from_claim(
            &ClaimRenderInput {
                claim: &unknown_claim,
                value_range_text: "12345",
                unit: "kPa",
                calibration_summary: None,
                flip_margin: None,
            },
            &reader,
        )
        .expect("build G-EXEC suppressed row"),
    ]
}

fn assemble_board_pack_spec(
    anchor: &LedgerAnchor,
    anchor_bytes_sha256: &str,
    run_cert_digest: &str,
    plan_cert_digest: &str,
    entries: Vec<ReportClaimEntry>,
    reverse_inputs: bool,
) -> ReportSpec {
    let mut anchors = vec![
        ReportAnchorRef {
            label: "ledger-anchor-board-pack".to_string(),
            anchor_id: format!("anc_{}_seq{}", anchor.cell_id, anchor.commit_sequence),
            sha256_hex: anchor_bytes_sha256.to_string(),
            locator: format!(
                "FMT-ANCHOR-1:epoch={}:seq={}:root={}",
                anchor.ledger_epoch,
                anchor.commit_sequence,
                anchor.state_root.to_hex()
            ),
        },
        ReportAnchorRef {
            label: "public-minestats-source".to_string(),
            anchor_id: "anc_public_minestats_2026q2".to_string(),
            sha256_hex: sha256(b"synthetic-public-minestats-2026q2").to_hex(),
            locator: "2026Q2:Gold AISC!L14".to_string(),
        },
    ];
    let mut certificates = vec![
        ReportCertificateRef {
            label: "bullion-assurance".to_string(),
            cert_id: "FMT-CERT-1".to_string(),
            digest_hex: run_cert_digest.to_string(),
            determinism_class: "BitwisePortable".to_string(),
        },
        ReportCertificateRef {
            label: "pushback-plan-cert".to_string(),
            cert_id: "FMT-PCERT-1".to_string(),
            digest_hex: plan_cert_digest.to_string(),
            determinism_class: "BitwisePortable".to_string(),
        },
    ];
    let mut claim_entries = entries;
    if reverse_inputs {
        anchors.reverse();
        certificates.reverse();
        claim_entries.reverse();
    }

    ReportSpec {
        title: "Quarterly Board Pack — Public Lane Assurance & Capital Summary".to_string(),
        subtitle: Some("Anchored deterministic regeneration check (GATE-REPORT-01)".to_string()),
        lane_label: "public-synthetic-demo".to_string(),
        issuer_disclaimer: Some(
            "Synthetic demonstration fixture; no affiliation with any issuer is implied."
                .to_string(),
        ),
        reader_clearance: Confidentiality::public(),
        anchors,
        certificates,
        sections: vec![ReportSection {
            heading: "Capital & Unit-Cost Evidence".to_string(),
            summary: "Anchored claims compiled from verified Bullion and Pushback certificates."
                .to_string(),
            entries: claim_entries,
            notes: vec![
                "All numeric claims cite persisted ledger anchors and sealed certificates."
                    .to_string(),
            ],
        }],
    }
}

#[test]
fn test_gate_report_01_board_pack_regenerates_byte_identically_from_anchor() {
    let tmp = TempDir::new("regen");

    // 1. Commit real board-pack records into an FMT-SEG-1 ledger segment and seal FMT-ANCHOR-1.
    let seg_path = tmp.path().join("board_pack.fseg");
    let mut writer = SegmentWriter::create(
        &seg_path,
        "CELL-BOARD-PACK-PUBLIC",
        0,
        GENESIS_PREV_HASH,
        Vec::new(),
    )
    .expect("create segment");
    let genesis_anchor = LedgerAnchor {
        format_version: FMT_ANCHOR_V1,
        cell_id: "CELL-BOARD-PACK-PUBLIC".to_string(),
        ledger_epoch: 1,
        commit_sequence: 0,
        adapter_registry_epoch: 1,
        schema_epoch: 1,
        policy_epoch: 1,
        privacy_epoch: 1,
        residency_epoch: 1,
        state_root: GENESIS_PREV_HASH,
    };
    let batch = DeltaBatch {
        format_version: FMT_LEDGER_V1,
        cell_id: "CELL-BOARD-PACK-PUBLIC".to_string(),
        epoch: 1,
        seq: 0,
        prev_hash: GENESIS_PREV_HASH,
        anchor: genesis_anchor,
        deltas: vec![DeltaOp::new(
            "board_pack/2026Q2/aisc_claim".to_string(),
            DeltaKind::Put,
            b"1468.50 USD/oz attributable".to_vec(),
        )],
        witnesses: Vec::new(),
        cross_cell_refs: Vec::new(),
    };
    let batch_hash = writer.append(&batch).expect("append ledger batch");
    let _footer = writer.seal().expect("seal segment");
    let seg_report = verify_segment_file(&seg_path).expect("offline verify_segment_file");
    assert_eq!(seg_report.record_count, 1);

    let anchor = LedgerAnchor {
        format_version: FMT_ANCHOR_V1,
        cell_id: "CELL-BOARD-PACK-PUBLIC".to_string(),
        ledger_epoch: 1,
        commit_sequence: 1,
        adapter_registry_epoch: 1,
        schema_epoch: 1,
        policy_epoch: 1,
        privacy_epoch: 1,
        residency_epoch: 1,
        state_root: batch_hash,
    };
    let anchor_bytes = anchor.to_bytes();
    let anchor_path = tmp.path().join("board_pack.anchor");
    fs::write(&anchor_path, &anchor_bytes).expect("write FMT-ANCHOR-1");

    // 2. Seal real FMT-CERT-1 and FMT-PCERT-1 certificates bound to the anchor & inputs.
    let inputs_dir = tmp.path().join("inputs");
    fs::create_dir_all(&inputs_dir).expect("mkdir inputs");
    let wb_bytes = b"synthetic-public-minestats-2026q2";
    fs::write(inputs_dir.join("minestats_2026q2.csv"), wb_bytes).expect("write input");

    let run_cert = Certificate::build(
        "board_pack_bullion_assure",
        "bd-265-gate",
        DeterminismClass::BitwisePortable,
        42,
        vec![InputDigest::new(
            "minestats",
            "minestats_2026q2.csv",
            sha256(wb_bytes),
        )],
        sha256(b"board-pack-metrics-out"),
        Some(anchor.clone()),
    )
    .expect("build FMT-CERT-1");
    let run_cert_path = tmp.path().join("bullion.fcert");
    fs::write(&run_cert_path, run_cert.to_bytes().expect("encode fcert")).expect("write fcert");
    let verified_cert =
        verify_certificate_file(&run_cert_path, Some(&inputs_dir)).expect("verify FMT-CERT-1");
    assert_eq!(
        verified_cert.certificate_digest,
        run_cert.certificate_digest
    );

    let pit_prob = ClosureProblem::from_requirements(vec![-300, 900], &[vec![], vec![0]])
        .expect("closure problem");
    let pit_sol = solve(&pit_prob).expect("solve pit");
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
        inputs: vec![InputDigest::new(
            "minestats",
            "minestats_2026q2.csv",
            sha256(wb_bytes),
        )],
        extra_refusal_codes: vec![],
    };
    let plan_cert =
        certify_ultimate_pit(&plan_meta, &pit_prob, &pit_sol).expect("seal FMT-PCERT-1");
    let plan_cert_path = tmp.path().join("plan.pcert");
    fs::write(&plan_cert_path, plan_cert.to_bytes().expect("encode pcert")).expect("write pcert");
    let verified_pcert =
        verify_plan_cert_file(&plan_cert_path, Some(&inputs_dir)).expect("verify FMT-PCERT-1");
    assert_eq!(
        verified_pcert.certificate_digest,
        plan_cert.certificate_digest
    );

    // 3. Initial board-pack render.
    let src_anchor = SourceAnchor::new(
        "minestats_2026q2.csv",
        sha256(wb_bytes).0,
        "2026Q2:Gold AISC!L14",
    );
    let anchor_sha = sha256(&anchor_bytes).to_hex();
    let spec_initial = assemble_board_pack_spec(
        &anchor,
        &anchor_sha,
        &run_cert.certificate_digest.to_hex(),
        &plan_cert.certificate_digest.to_hex(),
        build_board_pack_claims(&src_anchor),
        false,
    );
    let report_initial = render_report(&spec_initial).expect("render initial board pack");
    verify_rendered_report(&report_initial).expect("verify initial board pack");

    // Persist rendered board pack to disk.
    let md_path = tmp.path().join("board_pack.md");
    fs::write(&md_path, report_initial.markdown.as_bytes()).expect("write board_pack.md");

    // 4. Reload persisted anchor + certificates from disk and regenerate BOTH in canonical order
    //    AND in reversed input order -> MUST produce byte-identical Markdown & digests!
    let reloaded_anchor_bytes = fs::read(&anchor_path).expect("read anchor");
    let reloaded_anchor =
        LedgerAnchor::from_bytes(&reloaded_anchor_bytes).expect("decode FMT-ANCHOR-1");
    assert_eq!(reloaded_anchor, anchor);
    let reloaded_anchor_sha = sha256(&reloaded_anchor_bytes).to_hex();
    let reloaded_cert = verify_certificate_file(&run_cert_path, Some(&inputs_dir))
        .expect("reload & verify FMT-CERT-1");
    let reloaded_pcert = verify_plan_cert_file(&plan_cert_path, Some(&inputs_dir))
        .expect("reload & verify FMT-PCERT-1");

    for reverse_inputs in [false, true] {
        let spec_regen = assemble_board_pack_spec(
            &reloaded_anchor,
            &reloaded_anchor_sha,
            &reloaded_cert.certificate_digest.to_hex(),
            &reloaded_pcert.certificate_digest.to_hex(),
            build_board_pack_claims(&src_anchor),
            reverse_inputs,
        );
        let report_regen = render_report(&spec_regen).expect("regenerate board pack");
        verify_rendered_report(&report_regen).expect("verify regenerated board pack");

        assert_eq!(
            report_regen.markdown.as_bytes(),
            fs::read(&md_path).expect("read saved md").as_slice(),
            "GATE-REPORT-01 failed: regenerated bytes differ (reverse_inputs={reverse_inputs})"
        );
        assert_eq!(report_regen.markdown_sha256, report_initial.markdown_sha256);
        assert_eq!(report_regen.markdown_blake3, report_initial.markdown_blake3);
        assert_eq!(
            report_regen.canonical_inputs_digest,
            report_initial.canonical_inputs_digest
        );
    }

    // 5. Verify INV-002 non-authority flags, banner, G-EXEC suppression, and JSON metadata.
    assert!(!report_initial.authority_flags.reserve_disclosure_claim());
    assert!(!report_initial.authority_flags.execution_authorized());
    assert!(!report_initial.authority_flags.geotechnical_signoff());
    assert!(!report_initial.authority_flags.regulatory_compliance_claim());
    assert!(report_initial.markdown.contains(REPORT_NO_CLAIM_BANNER));
    assert_eq!(report_initial.claim_count, 3);
    assert_eq!(report_initial.suppressed_claim_count, 1);
    assert!(
        !report_initial.markdown.contains("12345"),
        "G-EXEC must suppress raw numeric text for Unknown knowledge-state claims"
    );
    let meta_json = render_report_metadata_json(&report_initial);
    assert!(meta_json.contains("\"reserve_disclosure_claim\":false"));
    assert!(meta_json.contains("\"execution_authorized\":false"));
    assert!(meta_json.contains("\"geotechnical_signoff\":false"));
    assert!(meta_json.contains("\"regulatory_compliance_claim\":false"));

    // 6. Tamper detection: flipping 1 byte of the rendered report refuses with FMINE-REF-505,
    //    and flipping 1 byte of the certificate fails offline fmine-verify with exit 8.
    let mut tampered_report = report_initial;
    tampered_report.markdown.push(' ');
    let report_err = verify_rendered_report(&tampered_report).unwrap_err();
    assert_eq!(report_err.code, "FMINE-REF-505");

    let mut bad_cert_bytes = fs::read(&run_cert_path).expect("read fcert");
    let idx = bad_cert_bytes.len() / 2;
    bad_cert_bytes[idx] ^= 0x80;
    let bad_cert_path = tmp.path().join("bullion_tampered.fcert");
    fs::write(&bad_cert_path, &bad_cert_bytes).expect("write tampered fcert");
    let cert_err = verify_certificate_file(&bad_cert_path, None).unwrap_err();
    assert!(matches!(cert_err, VerifyError::Tamper { .. }));
    assert_eq!(cert_err.exit_code(), 8);
}

#[test]
fn test_gate_report_01_refuses_mnpi_leak_into_public_board_pack() {
    let src_anchor = SourceAnchor::new(
        "embargoed_drill_results.csv",
        sha256(b"embargoed-mnpi").0,
        "Drill!B4",
    );
    let reg = LabelRegistry::new([], ["W-insider-2026q3"]).expect("wall registry");
    let wall = reg.wall("W-insider-2026q3").expect("wall");
    let mnpi_clearance = Confidentiality::mnpi(wall);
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
        mnpi_clearance.clone(),
        Vec::new(),
        Vec::new(),
        vec![src_anchor],
    );

    // Constructing the row under MNPI clearance succeeds, but attempting to render it inside a
    // public-clearance board pack MUST refuse (INV-007 monotone confidentiality wall).
    let mnpi_entry = ReportClaimEntry::from_claim(
        &ClaimRenderInput {
            claim: &mnpi_claim,
            value_range_text: "42.5",
            unit: "g/t Au",
            calibration_summary: None,
            flip_margin: None,
        },
        &mnpi_clearance,
    )
    .expect("MNPI reader may build MNPI row");

    let spec = ReportSpec {
        title: "Public Board Pack".to_string(),
        subtitle: None,
        lane_label: "public".to_string(),
        issuer_disclaimer: None,
        reader_clearance: Confidentiality::public(),
        anchors: vec![ReportAnchorRef {
            label: "anchor-1".to_string(),
            anchor_id: "anc_1".to_string(),
            sha256_hex: blake3_hash(b"anc-1").to_hex(),
            locator: "Cell!A1".to_string(),
        }],
        certificates: vec![ReportCertificateRef {
            label: "cert-1".to_string(),
            cert_id: "FMT-CERT-1".to_string(),
            digest_hex: blake3_hash(b"cert-1").to_hex(),
            determinism_class: "Exact".to_string(),
        }],
        sections: vec![ReportSection {
            heading: "Leak Attempt".to_string(),
            summary: String::new(),
            entries: vec![mnpi_entry],
            notes: vec![],
        }],
    };
    let err = render_report(&spec).expect_err("INV-007 must refuse MNPI leak into public report");
    assert_eq!(err.code, "FMINE-REF-301");
}
