//! `BD-223` (`G-HALL-1`, `G-HALL-5`, `G-HALL-6`, `INV-002`, GB-33):
//! Tests for the Hallmark classification support pack (zero class labels, mandatory E388/E159
//! heuristic caveats, GB-33 variogram-particle sensitivity across `ρ̄ ∈ {0.01, 0.02, 0.025, 0.03}`,
//! L1 hypothesis-weight conservation, Touchstone reconciliation record, `G-HALL-6` tenure flags,
//! internal non-CIM `"Inventory"` working tag wall, and `G-HALL-1` class-label smuggling refusals).

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use fmine_core::hash::{Digest32, blake3_hash};
use fmine_reserves::ownership::{RenewalState, TenureClaim, evaluate_tenure_g_hall_6};
use fmine_reserves::register::{DateYmd, ExactRatio};
use fmine_reserves::support_pack::{
    CAVEAT_MARGIN_SENSITIVITY, CAVEAT_PRODUCTION_VOLUME_STATIONARITY, ClassificationSupportPack,
    DomainReconciliationSummary, DomainSupportMetrics, HeuristicPolicyTriple, HypothesisMetalShare,
    SimulationHeuristicCheck, SupportPackLane, VariogramParticleProb,
    refuse_metric_threshold_classification,
};

fn d32(seed: &[u8]) -> Digest32 {
    blake3_hash(seed)
}

fn r(n: i128, d: i128) -> ExactRatio {
    ExactRatio::new(n, d).expect("ratio")
}

fn ymd(y: u16, m: u8, d: u8) -> DateYmd {
    DateYmd::new(y, m, d).expect("date")
}

fn sample_pack(with_internal_tag: bool) -> ClassificationSupportPack {
    let quarterly = HeuristicPolicyTriple::standard_quarterly_15_90().expect("q15/90");
    let annual = HeuristicPolicyTriple::standard_annual_15_90().expect("a15/90");

    // GB-33 variogram-particle sensitivity: exact numbers from plan §24.10!
    // At rho_bar = 0.01 (P=0.985) and 0.02 (P=0.919) exceeds 0.90; at 0.025 (P=0.883) and 0.03 (P=0.848) drops below!
    let gb33_particles = vec![
        VariogramParticleProb {
            particle_id: "VAR-RHO-0010".to_string(),
            mean_smu_correlation: r(1, 100),
            probability_within_tol: r(985, 1000),
        },
        VariogramParticleProb {
            particle_id: "VAR-RHO-0020".to_string(),
            mean_smu_correlation: r(2, 100),
            probability_within_tol: r(919, 1000),
        },
        VariogramParticleProb {
            particle_id: "VAR-RHO-0025".to_string(),
            mean_smu_correlation: r(25, 1000),
            probability_within_tol: r(883, 1000),
        },
        VariogramParticleProb {
            particle_id: "VAR-RHO-0030".to_string(),
            mean_smu_correlation: r(3, 100),
            probability_within_tol: r(848, 1000),
        },
    ];

    let vol_a = DomainSupportMetrics {
        volume_id: "VOL-MO-BSD-01".to_string(),
        domain_id: "MO-BSD".to_string(),
        kriging_efficiency: r(74, 100),
        slope_of_regression: r(88, 100),
        drill_spacing_m: r(25, 1),
        variogram_range_m: r(80, 1),
        distance_to_data_m: r(14, 1),
        extrapolated: false,
        internal_working_tag: if with_internal_tag {
            Some("Inventory".to_string())
        } else {
            None
        },
        simulation_checks: vec![
            SimulationHeuristicCheck {
                policy: quarterly,
                production_volume_tonnes: ExactRatio::from_i64(2_750_000),
                ensemble_probability: r(909, 1000),
                particle_sensitivity: gb33_particles.clone(),
            },
            SimulationHeuristicCheck {
                policy: annual,
                production_volume_tonnes: ExactRatio::from_i64(11_000_000),
                ensemble_probability: r(964, 1000),
                particle_sensitivity: gb33_particles,
            },
        ],
        hypothesis_shares: vec![
            HypothesisMetalShare {
                hypothesis_id: "HYP-BRECCIA-CONTINUOUS".to_string(),
                posterior_weight: r(65, 100),
                metal_share_if_true: r(100, 100),
            },
            HypothesisMetalShare {
                hypothesis_id: "HYP-FAULT-OFFSET".to_string(),
                posterior_weight: r(35, 100),
                metal_share_if_true: r(78, 100),
            },
        ],
        reconciliation_record: vec![DomainReconciliationSummary {
            analogous_domain_id: "MO-BSD-BENCH-2025".to_string(),
            period_label: "FY2025 F1A/F1B".to_string(),
            tonnage_factor: r(99, 100),
            grade_factor: r(106, 100),
            metal_factor: r(105, 100),
        }],
    };

    let pv_tenure = TenureClaim {
        instrument_id: "PV-NARANJO-STARTER-DAM".to_string(),
        deposit_id: "pueblo_viejo".to_string(),
        jurisdiction: "Dominican Republic".to_string(),
        expiry: None,
        renewal_state: RenewalState::Pending {
            expected: ymd(2027, 3, 31),
        },
        depended_on_from: ymd(2030, 1, 1),
        depended_on_to: ymd(2048, 12, 31),
        condition_note: Some(
            "Starter-dam permit pending; ~680 households resettlement".to_string(),
        ),
        evidence_ref: "PV TR 2026 p.264, E269".to_string(),
    };
    let tenure_assess = evaluate_tenure_g_hall_6(&[pv_tenure], ymd(2026, 2, 27)).expect("g-hall-6");

    ClassificationSupportPack {
        pack_id: "SPK-PV-2026-01".to_string(),
        deposit_id: "pueblo_viejo".to_string(),
        as_of_date: ymd(2026, 2, 27),
        data_verification_ref: "DVI-BD174-PV-2026".to_string(),
        data_verification_digest: d32(b"bd174:pv-data-verification-index"),
        volumes: vec![vol_a],
        tenure_flags: Vec::new(),
    }
    .with_tenure_assessment(&tenure_assess)
}

/// BD-223: support pack renders deterministically with mandatory caveats, GB-33 particle
/// sensitivity, L1 hypothesis shares, Touchstone reconciliation, BD-174 index ref, and G-HALL-6
/// tenure flags — with ZERO CIM/JORC class labels anywhere in the output.
#[test]
fn test_bd223_support_pack_renders_without_class_labels_and_is_deterministic() {
    let pack = sample_pack(false);
    let rendered = pack
        .render(SupportPackLane::PublicMethodology)
        .expect("public render");
    let rendered_repeat = pack
        .render(SupportPackLane::PublicMethodology)
        .expect("repeat render");

    assert_eq!(rendered, rendered_repeat);
    assert_eq!(rendered.digest, rendered_repeat.digest);
    assert!(!rendered.emits_class_labels());
    assert!(!rendered.reserve_disclosure_claim());

    // Fresh-eyes regression: permuting particles, hypotheses, and simulation checks leaves text & digest IDENTICAL!
    let mut permuted = pack;
    permuted.volumes[0].simulation_checks.reverse();
    for chk in &mut permuted.volumes[0].simulation_checks {
        chk.particle_sensitivity.reverse();
    }
    permuted.volumes[0].hypothesis_shares.reverse();
    let rendered_perm = permuted
        .render(SupportPackLane::PublicMethodology)
        .expect("permuted render");
    assert_eq!(rendered, rendered_perm);

    // Fresh-eyes regression: cross-deposit tenure flag is filtered by with_tenure_assessment and refused on direct injection!
    let kibali_claim = TenureClaim {
        instrument_id: "KIBALI-PE-2029".to_string(),
        deposit_id: "kibali".to_string(),
        jurisdiction: "DRC".to_string(),
        expiry: Some(ymd(2029, 5, 11)),
        renewal_state: RenewalState::Granted,
        depended_on_from: ymd(2026, 1, 1),
        depended_on_to: ymd(2043, 12, 31),
        condition_note: None,
        evidence_ref: "E245".to_string(),
    };
    let kibali_assess = evaluate_tenure_g_hall_6(&[kibali_claim], ymd(2026, 2, 27)).expect("kib");
    let filtered = sample_pack(false).with_tenure_assessment(&kibali_assess);
    assert!(filtered.tenure_flags.is_empty());
    let mut injected = sample_pack(false);
    injected.tenure_flags.push(kibali_assess.flags[0].clone());
    assert_eq!(
        injected
            .render(SupportPackLane::InternalQp)
            .expect_err("cross-deposit tenure flag refused")
            .to_refusal()
            .code,
        "FMINE-REF-105"
    );

    // Mandatory §24.4 caveats (E388 & E159) always present!
    assert!(rendered.text.contains(CAVEAT_MARGIN_SENSITIVITY));
    assert!(
        rendered
            .text
            .contains(CAVEAT_PRODUCTION_VOLUME_STATIONARITY)
    );
    // GB-33 variogram particle sensitivity, hypothesis shares, Touchstone recon, BD-174 ref, G-HALL-6 flag:
    assert!(rendered.text.contains("VAR-RHO-0025"));
    assert!(rendered.text.contains("HYP-FAULT-OFFSET"));
    assert!(rendered.text.contains("MO-BSD-BENCH-2025"));
    assert!(rendered.text.contains("DVI-BD174-PV-2026"));
    assert!(rendered.text.contains("PV-NARANJO-STARTER-DAM"));

    // Verify ZERO CIM/JORC/S-K 1300 class words appear anywhere in rendered text!
    let lower = rendered.text.to_ascii_lowercase();
    for forbidden in [
        "measured",
        "indicated",
        "inferred",
        "proved",
        "proven",
        "probable",
        "suggested class",
    ] {
        assert!(
            !lower.contains(forbidden),
            "G-HALL-1 violation: support pack emitted forbidden token '{forbidden}'"
        );
    }
}

/// BD-223 guards: G-HALL-1 refuses class-label smuggling & metric-thresholding; G-HALL-5 refuses
/// internal non-CIM `"Inventory"` tag on public lane while permitting it on InternalQp lane;
/// non-conserving hypothesis weights refused with FMINE-REF-101.
#[test]
fn test_bd223_g_hall_1_class_smuggling_g_hall_5_internal_inventory_and_conservation() {
    // 1. Explicit metric-thresholding classification API unconditionally refuses (G-HALL-1).
    assert_eq!(
        refuse_metric_threshold_classification("KE >= 0.70 && P >= 0.90 -> Measured")
            .to_refusal()
            .code,
        "FMINE-REF-109"
    );

    // 2. Internal non-CIM `"Inventory"` working tag (Pueblo Viejo §24.4):
    //    - Permitted on SupportPackLane::InternalQp;
    //    - Refused on SupportPackLane::PublicMethodology with FMINE-REF-301 (exit 7, G-HALL-5)!
    let internal_pack = sample_pack(true);
    let qp_view = internal_pack
        .render(SupportPackLane::InternalQp)
        .expect("internal QP renders Inventory tag");
    assert!(qp_view.text.contains("internal_tag=Inventory"));

    let pub_err = internal_pack
        .render(SupportPackLane::PublicMethodology)
        .expect_err("public lane refuses internal working tag");
    assert_eq!(
        (pub_err.to_refusal().code, pub_err.to_refusal().exit_code),
        ("FMINE-REF-301", 7)
    );

    // 3. G-HALL-1 refuses smuggling a CIM/JORC class name into volume_id, domain_id, or internal_working_tag!
    let mut smuggled = sample_pack(false);
    smuggled.volumes[0].internal_working_tag = Some("Probable-Candidate".to_string());
    assert_eq!(
        smuggled
            .render(SupportPackLane::InternalQp)
            .expect_err("smuggled class token refused")
            .to_refusal()
            .code,
        "FMINE-REF-109"
    );

    let mut smuggled_phrase = sample_pack(false);
    smuggled_phrase.volumes[0].internal_working_tag = Some("Suggested Class A".to_string());
    assert_eq!(
        smuggled_phrase
            .render(SupportPackLane::InternalQp)
            .expect_err("suggested class phrase refused")
            .to_refusal()
            .code,
        "FMINE-REF-109"
    );

    // 4. L1 hypothesis weights not summing to 1 refused with FMINE-REF-101!
    let mut bad_hyp = sample_pack(false);
    bad_hyp.volumes[0].hypothesis_shares[1].posterior_weight = r(40, 100);
    assert_eq!(
        bad_hyp
            .render(SupportPackLane::InternalQp)
            .expect_err("non-conserving hypothesis weights refused")
            .to_refusal()
            .code,
        "FMINE-REF-101"
    );
}
