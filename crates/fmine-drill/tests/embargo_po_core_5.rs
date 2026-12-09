//! `BD-170` (`PO-CORE-5`) integration & wall-differential tests:
//! - Embargoed, pre-release, and unlabelled `AssayResult`s NEVER appear in `Public` or `Unwalled`
//!   projections and NEVER enter public-basis composites.
//! - Wall differential: ledger WITH embargoed results produces byte-identical `Public` results and
//!   length-weighted composites as ledger WITHOUT them.
//! - Human-gated `prepare_embargo_release` refuses AI agents and unauthorized humans (`FMINE-REF-301`,
//!   exit 7) and produces a valid `Change::Supersede` accepted by `drill_law` for authorized humans.
//! - `drill_law` refuses initial `Put` in `Released`, dangling `result_id`, `Released -> Embargoed`
//!   reversion, and pulling `released_at_ns` earlier.
//! - Walled insider reads record verifiable hash-chained `AccessEvent`s with exact per-wall insider
//!   rosters.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;

use fmine_authz::macaroon::{Caveat, FmKeyRing, KeyId, PrincipalKind, SecretKey};
use fmine_authz::wall::{AccessLog, compile_clearance};
use fmine_claim::{AdditivityClass, LabelRegistry, SpatialSupport};
use fmine_core::hash::sha256;
use fmine_drill::composite::{Domain, Residual, Rule, Weighting, composite};
use fmine_drill::embargo::{
    ResultProjectionBasis, collect_ledger_results_as_of_seq, collect_ledger_results_for_basis,
    export_result_public, prepare_embargo_release, prepare_embargo_release_logged,
    project_results_for_basis, public_sample_inputs,
};
use fmine_drill::join::Span;
use fmine_drill::records::{
    AssayMethod, AssayResult, AssayValue, CertificateRef, Collar, Dispatch, DrillRecord,
    EmbargoStatus, HoleType, Interval, LabCertificate, Logger, Position, PositionMethod,
    QaqcRegime, RecordKind, ResultEmbargo, Sample, SampleType, decode_version, encode_version,
};
use fmine_drill::store::{Change, commit, current};
use fmine_ledger::l0::L0Ledger;
use fmine_units::Qty;

fn test_ring() -> FmKeyRing {
    FmKeyRing::with_derived_retired(
        KeyId::new("k-drill-emb-1").expect("key id"),
        SecretKey::from_bytes([0x42; 32], "active").expect("secret"),
        b"bd-170-po-core-5",
    )
    .expect("ring")
}

fn test_registry() -> LabelRegistry {
    LabelRegistry::new(["syn_jv_north"], ["W-DRILL-26", "W-DRILL-OTHER"]).expect("registry")
}

fn collar(hole_id: &str) -> Collar {
    Collar {
        hole_id: hole_id.to_string(),
        hole_type: HoleType::Diamond,
        program: "2026-stepout".to_string(),
        planned: None,
        actual: Some(Position {
            crs: "EPSG:32735".to_string(),
            easting_m: Qty::new(421_000.0),
            northing_m: Qty::new(8_652_000.0),
            elevation_m: Qty::new(1_300.0),
            method: PositionMethod::TotalStation,
            sigma_horizontal_m: Qty::new(0.05),
            sigma_vertical_m: Qty::new(0.1),
        }),
    }
}

fn interval(id: &str, hole_id: &str, from_mm: u64, to_mm: u64) -> Interval {
    Interval {
        interval_id: id.to_string(),
        hole_id: hole_id.to_string(),
        from_mm,
        to_mm,
        recovery: None,
        lithology: "granodiorite".to_string(),
        alteration: None,
        mineralization: "pyrite-chalcopyrite".to_string(),
        weathering: "fresh".to_string(),
        logger: Logger::Human {
            logger_id: "geo-01".to_string(),
        },
    }
}

fn sample(id: &str, interval_id: &str) -> Sample {
    Sample {
        sample_id: id.to_string(),
        interval_ids: vec![interval_id.to_string()],
        mass_g: Some(Qty::new(2_500.0)),
        sample_type: SampleType::HalfCore,
        splitter: "diamond-saw".to_string(),
        custody: Vec::new(),
    }
}

fn cert(id: &str) -> LabCertificate {
    LabCertificate {
        certificate_id: id.to_string(),
        lab: "ALS-Reno".to_string(),
        original_sha256: sha256(id.as_bytes()),
        cas_root: sha256(format!("cas:{id}").as_bytes()),
        media_type: "application/pdf".to_string(),
        issued_at_ns: 1_000,
    }
}

fn assay(id: &str, sample_id: &str, dispatch_id: &str, grade_frac: f64) -> AssayResult {
    AssayResult {
        result_id: id.to_string(),
        sample_id: sample_id.to_string(),
        dispatch_id: dispatch_id.to_string(),
        analyte: "Au".to_string(),
        method: AssayMethod::FireAssayAas,
        value: AssayValue::Measured {
            mass_fraction: Qty::new(grade_frac),
        },
        lab: "ALS-Reno".to_string(),
        lab_batch: "B-2026-01".to_string(),
        certificate: CertificateRef::Certificate {
            certificate_id: "CERT-1".to_string(),
        },
        qaqc_regime: QaqcRegime::Current,
        received_at_ns: 1_100,
    }
}

fn setup_base_cell(
    include_embargoed_and_unlabelled: bool,
) -> (L0Ledger, fmine_ledger::cell::CellLease) {
    let mut ledger = L0Ledger::new();
    let lease = ledger
        .create_cell("cell-drill-1", "writer-1")
        .expect("cell");
    let ring = test_ring();
    let reg = test_registry();

    let mut sample_ids = vec!["S-1".to_string()];
    if include_embargoed_and_unlabelled {
        sample_ids.push("S-2".to_string());
        sample_ids.push("S-3".to_string());
    }
    let mut initial = vec![
        Change::Put(DrillRecord::Collar(collar("H-1"))),
        Change::Put(DrillRecord::Interval(interval("I-1", "H-1", 0, 2_000))),
        Change::Put(DrillRecord::Sample(sample("S-1", "I-1"))),
        Change::Put(DrillRecord::LabCertificate(cert("CERT-1"))),
        Change::Put(DrillRecord::Dispatch(Dispatch {
            dispatch_id: "D-1".to_string(),
            lab: "ALS-Reno".to_string(),
            sample_ids,
            dispatched_at_ns: 900,
        })),
        Change::Put(DrillRecord::AssayResult(assay(
            "R-PUB", "S-1", "D-1", 1.5e-6,
        ))),
        Change::Put(DrillRecord::ResultEmbargo(ResultEmbargo {
            result_id: "R-PUB".to_string(),
            state: EmbargoStatus::Embargoed {
                wall_id: "W-DRILL-26".to_string(),
                since_ns: 1_000,
            },
        })),
    ];
    if include_embargoed_and_unlabelled {
        initial.push(Change::Put(DrillRecord::Interval(interval(
            "I-2", "H-1", 2_000, 4_000,
        ))));
        initial.push(Change::Put(DrillRecord::Interval(interval(
            "I-3", "H-1", 4_000, 6_000,
        ))));
        initial.push(Change::Put(DrillRecord::Sample(sample("S-2", "I-2"))));
        initial.push(Change::Put(DrillRecord::Sample(sample("S-3", "I-3"))));
        // High-grade bonanza discovery still embargoed behind W-DRILL-26:
        initial.push(Change::Put(DrillRecord::AssayResult(assay(
            "R-EMBARGO",
            "S-2",
            "D-1",
            45.0e-6,
        ))));
        initial.push(Change::Put(DrillRecord::ResultEmbargo(ResultEmbargo {
            result_id: "R-EMBARGO".to_string(),
            state: EmbargoStatus::Embargoed {
                wall_id: "W-DRILL-26".to_string(),
                since_ns: 1_000,
            },
        })));
        // Unlabelled result (no ResultEmbargo record -> fail-closed!):
        initial.push(Change::Put(DrillRecord::AssayResult(assay(
            "R-UNLABELLED",
            "S-3",
            "D-1",
            12.0e-6,
        ))));
    }
    commit(&mut ledger, &lease, &initial).expect("initial commit");

    // Release ONLY R-PUB at released_at_ns = 2_000 via authorized human token.
    let human_releaser = ring
        .mint(
            "tok-rel-human",
            "fmine://corebox",
            vec![
                Caveat::Principal {
                    kind: PrincipalKind::Human,
                    id: "vp-exploration".to_string(),
                },
                Caveat::MnpiWall("W-DRILL-26".to_string()),
                Caveat::MnpiRelease,
            ],
        )
        .expect("mint");
    let emb_pub = match current(&ledger, "cell-drill-1", RecordKind::ResultEmbargo, "R-PUB")
        .expect("read")
        .expect("present")
        .record
    {
        DrillRecord::ResultEmbargo(e) => e,
        _ => panic!("expected ResultEmbargo"),
    };
    let rel_change = prepare_embargo_release(
        &ring,
        &human_releaser,
        &reg,
        &emb_pub,
        "NR-2026-08-15",
        2_000,
        1_800,
        "Q3 news release issued",
    )
    .expect("prepare release");
    commit(&mut ledger, &lease, &[rel_change]).expect("commit release");

    (ledger, lease)
}

#[test]
fn test_po_core_5_wall_differential_public_and_unwalled_projections_and_composites() {
    let (ledger_clean, _) = setup_base_cell(false);
    let (ledger_with_mnpi, _) = setup_base_cell(true);

    // Pre-release (t = 1_999 < 2_000): NEITHER ledger exposes R-PUB, R-EMBARGO, or R-UNLABELLED!
    let pre_clean = collect_ledger_results_for_basis(
        &ledger_clean,
        "cell-drill-1",
        ResultProjectionBasis::Public { as_of_ns: 1_999 },
        None,
    )
    .expect("pre clean");
    let pre_mnpi = collect_ledger_results_for_basis(
        &ledger_with_mnpi,
        "cell-drill-1",
        ResultProjectionBasis::Public { as_of_ns: 1_999 },
        None,
    )
    .expect("pre mnpi");
    assert!(pre_clean.is_empty());
    assert_eq!(pre_clean, pre_mnpi);

    // Post-release (t = 2_000): BOTH ledgers expose ONLY R-PUB, byte-identically!
    let pub_clean = collect_ledger_results_for_basis(
        &ledger_clean,
        "cell-drill-1",
        ResultProjectionBasis::Public { as_of_ns: 2_000 },
        None,
    )
    .expect("pub clean");
    let pub_mnpi = collect_ledger_results_for_basis(
        &ledger_with_mnpi,
        "cell-drill-1",
        ResultProjectionBasis::Public { as_of_ns: 2_000 },
        None,
    )
    .expect("pub mnpi");
    assert_eq!(pub_clean.len(), 1);
    assert_eq!(pub_clean[0].result_id, "R-PUB");
    assert_eq!(pub_clean, pub_mnpi);

    // Unwalled basis also excludes both R-EMBARGO and R-UNLABELLED (fail-closed!).
    let unwalled = collect_ledger_results_for_basis(
        &ledger_with_mnpi,
        "cell-drill-1",
        ResultProjectionBasis::Unwalled { as_of_ns: 2_000 },
        None,
    )
    .expect("unwalled");
    assert_eq!(unwalled, pub_clean);

    // Public-basis compositing differential: bonanza embargoed intercept (45 g/t) and unlabelled
    // intercept (12 g/t) MUST NEVER alter public-basis composites!
    let intervals = vec![
        interval("I-1", "H-1", 0, 2_000),
        interval("I-2", "H-1", 2_000, 4_000),
        interval("I-3", "H-1", 4_000, 6_000),
    ];
    let samples = vec![
        sample("S-1", "I-1"),
        sample("S-2", "I-2"),
        sample("S-3", "I-3"),
    ];
    let all_results = vec![
        assay("R-PUB", "S-1", "D-1", 1.5e-6),
        assay("R-EMBARGO", "S-2", "D-1", 45.0e-6),
        assay("R-UNLABELLED", "S-3", "D-1", 12.0e-6),
    ];
    let mut embargoes = BTreeMap::new();
    embargoes.insert(
        "R-PUB".to_string(),
        ResultEmbargo {
            result_id: "R-PUB".to_string(),
            state: EmbargoStatus::Released {
                wall_id: "W-DRILL-26".to_string(),
                since_ns: 1_000,
                public_ref: "NR-2026-08-15".to_string(),
                released_at_ns: 2_000,
                released_by_human_id: "vp-exploration".to_string(),
            },
        },
    );
    embargoes.insert(
        "R-EMBARGO".to_string(),
        ResultEmbargo {
            result_id: "R-EMBARGO".to_string(),
            state: EmbargoStatus::Embargoed {
                wall_id: "W-DRILL-26".to_string(),
                since_ns: 1_000,
            },
        },
    );

    let inputs_with_mnpi = public_sample_inputs(
        "H-1",
        &intervals,
        &samples,
        &all_results,
        &embargoes,
        "Au",
        2_000,
    )
    .expect("public inputs with mnpi");
    let inputs_clean = public_sample_inputs(
        "H-1",
        &intervals,
        &samples,
        &all_results[..1],
        &embargoes,
        "Au",
        2_000,
    )
    .expect("public inputs clean");
    assert_eq!(inputs_with_mnpi, inputs_clean);
    assert_eq!(inputs_with_mnpi.len(), 1);

    let domains = vec![Domain {
        code: "OX".to_string(),
        span: Span {
            from_mm: 0,
            to_mm: 6_000,
        },
    }];
    let rule = Rule {
        length_mm: 6_000,
        weighting: Weighting::Length,
        residual: Residual::Keep,
        additivity: AdditivityClass::IntensiveWeighted,
        input_support: SpatialSupport::PointCore,
    };
    let comp_with_mnpi = composite(&domains, &inputs_with_mnpi, &rule).expect("comp mnpi");
    let comp_clean = composite(&domains, &inputs_clean, &rule).expect("comp clean");
    assert_eq!(comp_with_mnpi, comp_clean);
    assert_eq!(comp_with_mnpi.composites[0].sampled_mm, 2_000);
    assert!((comp_with_mnpi.composites[0].value.unwrap().lo.value() - 1.5e-6).abs() < 1e-18);
}

#[test]
fn test_po_core_5_human_release_gates_insider_logging_and_drill_law_invariants() {
    let (mut ledger, lease) = setup_base_cell(true);
    let ring = test_ring();
    let reg = test_registry();

    let emb_active = match current(
        &ledger,
        "cell-drill-1",
        RecordKind::ResultEmbargo,
        "R-EMBARGO",
    )
    .expect("read")
    .expect("present")
    .record
    {
        DrillRecord::ResultEmbargo(e) => e,
        _ => panic!("expected ResultEmbargo"),
    };

    // 1. Canonical encode/decode round-trip for both Embargoed and Released.
    let bytes = encode_version(&DrillRecord::ResultEmbargo(emb_active.clone()), None).expect("enc");
    let dec = decode_version(&bytes).expect("dec");
    assert_eq!(dec.record, DrillRecord::ResultEmbargo(emb_active.clone()));

    // 2. Agent holding W-DRILL-26 + MnpiRelease CANNOT release (FMINE-REF-301, exit 7).
    let agent_tok = ring
        .mint(
            "tok-agent",
            "fmine://corebox",
            vec![
                Caveat::Principal {
                    kind: PrincipalKind::Agent,
                    id: "bot-geo".to_string(),
                },
                Caveat::MnpiWall("W-DRILL-26".to_string()),
                Caveat::MnpiRelease,
            ],
        )
        .expect("mint");
    let err_agent = prepare_embargo_release(
        &ring,
        &agent_tok,
        &reg,
        &emb_active,
        "NR-2026-09",
        3_000,
        2_500,
        "unauthorized agent release",
    )
    .expect_err("agent cannot release");
    assert_eq!(
        (
            err_agent.to_refusal().code,
            err_agent.to_refusal().exit_code
        ),
        ("FMINE-REF-301", 7)
    );

    // 3. Human cleared for WRONG wall (W-DRILL-OTHER) CANNOT release W-DRILL-26.
    let wrong_wall_human = ring
        .mint(
            "tok-wrong-wall",
            "fmine://corebox",
            vec![
                Caveat::Principal {
                    kind: PrincipalKind::Human,
                    id: "geo-other".to_string(),
                },
                Caveat::MnpiWall("W-DRILL-OTHER".to_string()),
                Caveat::MnpiRelease,
            ],
        )
        .expect("mint");
    let err_wrong_wall = prepare_embargo_release(
        &ring,
        &wrong_wall_human,
        &reg,
        &emb_active,
        "NR-2026-09",
        3_000,
        2_500,
        "wrong wall",
    )
    .expect_err("wrong wall refused");
    assert_eq!(err_wrong_wall.to_refusal().code, "FMINE-REF-301");

    // 4. Walled insider read logs hash-chained AccessEvent and populates per-wall insider roster.
    let insider_tok = ring
        .mint(
            "tok-insider-geo",
            "fmine://corebox",
            vec![
                Caveat::Principal {
                    kind: PrincipalKind::Human,
                    id: "chief-geologist".to_string(),
                },
                Caveat::MnpiWall("W-DRILL-26".to_string()),
            ],
        )
        .expect("mint");
    let insider_clear = compile_clearance(&ring, &insider_tok, &reg, 2_500).expect("compile");
    let mut access_log = AccessLog::new();
    let walled_visible = collect_ledger_results_for_basis(
        &ledger,
        "cell-drill-1",
        ResultProjectionBasis::Walled {
            clearance: &insider_clear,
            registry: &reg,
            as_of_ns: 2_500,
        },
        Some(&mut access_log),
    )
    .expect("walled read");
    // Insider cleared for W-DRILL-26 sees R-PUB, R-EMBARGO, and R-UNLABELLED (internal <= mnpi).
    assert_eq!(walled_visible.len(), 3);
    assert!(access_log.verify_chain());
    assert_eq!(
        access_log.insider_principals_for_wall("W-DRILL-26"),
        vec!["chief-geologist".to_string()]
    );

    // 5. Insider WITHOUT MnpiRelease is refused on direct public export (FMINE-REF-301) and wall
    //    name never leaks for an outsider!
    let outsider_tok = ring
        .mint(
            "tok-outsider",
            "fmine://public",
            vec![
                Caveat::Principal {
                    kind: PrincipalKind::Agent,
                    id: "public-bot".to_string(),
                },
                Caveat::Scope("public_read".to_string()),
            ],
        )
        .expect("mint");
    let outsider_clear = compile_clearance(&ring, &outsider_tok, &reg, 2_500).expect("compile");
    let r_embargo = assay("R-EMBARGO", "S-2", "D-1", 45.0e-6);
    let exp_err = export_result_public(
        &r_embargo,
        Some(&emb_active),
        &outsider_clear,
        &reg,
        2_500,
        &mut access_log,
    )
    .expect_err("outsider export refused");
    assert_eq!(
        (exp_err.to_refusal().code, exp_err.to_refusal().exit_code),
        ("FMINE-REF-301", 7)
    );
    assert!(!exp_err.to_string().contains("W-DRILL-26"));
    assert!(access_log.verify_chain());

    // 6. drill_law invariants:
    // (a) Initial Put directly in Released is refused.
    let direct_rel = Change::Put(DrillRecord::ResultEmbargo(ResultEmbargo {
        result_id: "R-UNLABELLED".to_string(),
        state: EmbargoStatus::Released {
            wall_id: "W-DRILL-26".to_string(),
            since_ns: 1_000,
            public_ref: "NR-FAKE".to_string(),
            released_at_ns: 2_000,
            released_by_human_id: "vp-exploration".to_string(),
        },
    }));
    assert!(commit(&mut ledger, &lease, &[direct_rel]).is_err());

    // (b) Reversion from Released -> Embargoed is refused.
    let revert = Change::Supersede {
        record: DrillRecord::ResultEmbargo(ResultEmbargo {
            result_id: "R-PUB".to_string(),
            state: EmbargoStatus::Embargoed {
                wall_id: "W-DRILL-26".to_string(),
                since_ns: 1_000,
            },
        }),
        reason: "try to un-release".to_string(),
    };
    assert!(commit(&mut ledger, &lease, &[revert]).is_err());

    // (c) Moving released_at_ns earlier is refused.
    let earlier_rel = Change::Supersede {
        record: DrillRecord::ResultEmbargo(ResultEmbargo {
            result_id: "R-PUB".to_string(),
            state: EmbargoStatus::Released {
                wall_id: "W-DRILL-26".to_string(),
                since_ns: 1_000,
                public_ref: "NR-2026-08-15".to_string(),
                released_at_ns: 1_500,
                released_by_human_id: "vp-exploration".to_string(),
            },
        }),
        reason: "pull release earlier".to_string(),
    };
    assert!(commit(&mut ledger, &lease, &[earlier_rel]).is_err());

    // (d) Dangling result_id is refused.
    let dangling = Change::Put(DrillRecord::ResultEmbargo(ResultEmbargo {
        result_id: "R-DOES-NOT-EXIST".to_string(),
        state: EmbargoStatus::Embargoed {
            wall_id: "W-DRILL-26".to_string(),
            since_ns: 1_000,
        },
    }));
    assert!(commit(&mut ledger, &lease, &[dangling]).is_err());

    // 7. Unregistered wall in project_results_for_basis fails closed even for a walled reader.
    let mut bad_emb = BTreeMap::new();
    bad_emb.insert(
        "R-EMBARGO".to_string(),
        ResultEmbargo {
            result_id: "R-EMBARGO".to_string(),
            state: EmbargoStatus::Embargoed {
                wall_id: "W-UNREGISTERED-99".to_string(),
                since_ns: 1_000,
            },
        },
    );
    let projected = project_results_for_basis(
        &[r_embargo],
        &bad_emb,
        ResultProjectionBasis::Walled {
            clearance: &insider_clear,
            registry: &reg,
            as_of_ns: 2_500,
        },
        None,
    );
    assert!(projected.is_empty());

    // 8. Fresh-eyes security regressions:
    // (a) Confused-deputy: a Released ResultEmbargo for R-PUB keyed under R-EMBARGO or passed to
    //     export_result_public(&r_embargo, Some(&emb_pub), ...) MUST fail closed!
    let r_embargo_again = assay("R-EMBARGO", "S-2", "D-1", 45.0e-6);
    let emb_pub = match current(&ledger, "cell-drill-1", RecordKind::ResultEmbargo, "R-PUB")
        .expect("read pub")
        .expect("present")
        .record
    {
        DrillRecord::ResultEmbargo(e) => e,
        _ => panic!("expected ResultEmbargo"),
    };
    let mut poisoned_map = BTreeMap::new();
    poisoned_map.insert("R-EMBARGO".to_string(), emb_pub.clone());
    assert!(
        project_results_for_basis(
            std::slice::from_ref(&r_embargo_again),
            &poisoned_map,
            ResultProjectionBasis::Public { as_of_ns: 5_000 },
            None,
        )
        .is_empty(),
        "mismatched ResultEmbargo.result_id must never expose an assay publicly"
    );
    assert!(
        project_results_for_basis(
            std::slice::from_ref(&r_embargo_again),
            &poisoned_map,
            ResultProjectionBasis::Walled {
                clearance: &insider_clear,
                registry: &reg,
                as_of_ns: 5_000,
            },
            None,
        )
        .is_empty(),
        "mismatched ResultEmbargo.result_id must fail closed even on walled read"
    );
    let cd_err = export_result_public(
        &r_embargo_again,
        Some(&emb_pub),
        &outsider_clear,
        &reg,
        5_000,
        &mut access_log,
    )
    .expect_err("confused-deputy export refused");
    assert_eq!(
        (cd_err.to_refusal().code, cd_err.to_refusal().exit_code),
        ("FMINE-REF-301", 7)
    );

    // (b) as_of prefix replay (INV-016): before batch 1 (release batch), R-PUB is NOT public even
    //     when as_of_ns >= 2_000; after batch 1 (committed_count = 2), R-PUB is public.
    let before_release_batch = collect_ledger_results_as_of_seq(
        &ledger,
        "cell-drill-1",
        1,
        ResultProjectionBasis::Public { as_of_ns: 5_000 },
        None,
    )
    .expect("as_of seq 1");
    assert!(before_release_batch.is_empty());
    let after_release_batch = collect_ledger_results_as_of_seq(
        &ledger,
        "cell-drill-1",
        2,
        ResultProjectionBasis::Public { as_of_ns: 5_000 },
        None,
    )
    .expect("as_of seq 2");
    assert_eq!(after_release_batch.len(), 1);
    assert_eq!(after_release_batch[0].result_id, "R-PUB");

    // (c) drill_law forbids swapping wall_id on Embargoed -> Embargoed supersession (INV-007).
    let swap_wall = Change::Supersede {
        record: DrillRecord::ResultEmbargo(ResultEmbargo {
            result_id: "R-EMBARGO".to_string(),
            state: EmbargoStatus::Embargoed {
                wall_id: "W-DRILL-OTHER".to_string(),
                since_ns: 1_000,
            },
        }),
        reason: "attempt to launder wall".to_string(),
    };
    assert!(commit(&mut ledger, &lease, &[swap_wall]).is_err());

    // (d) prepare_embargo_release_logged appends verifiable AccessEvents on both refusal and success.
    let mut release_log = AccessLog::new();
    let _ = prepare_embargo_release_logged(
        &ring,
        &wrong_wall_human,
        &reg,
        &emb_active,
        "NR-2026-10",
        3_000,
        2_500,
        "wrong wall attempt",
        Some(&mut release_log),
    )
    .expect_err("wrong wall refused");
    assert_eq!(release_log.events().len(), 1);
    assert!(
        release_log
            .insider_principals_for_wall("W-DRILL-26")
            .is_empty()
    );

    let ok_human = ring
        .mint(
            "tok-ok-rel",
            "fmine://corebox",
            vec![
                Caveat::Principal {
                    kind: PrincipalKind::Human,
                    id: "vp-geo-release".to_string(),
                },
                Caveat::MnpiWall("W-DRILL-26".to_string()),
                Caveat::MnpiRelease,
            ],
        )
        .expect("mint");
    let _ = prepare_embargo_release_logged(
        &ring,
        &ok_human,
        &reg,
        &emb_active,
        "NR-2026-10",
        3_000,
        2_500,
        "authorized public release",
        Some(&mut release_log),
    )
    .expect("authorized release");
    assert_eq!(release_log.events().len(), 2);
    assert!(release_log.verify_chain());
    assert_eq!(
        release_log.insider_principals_for_wall("W-DRILL-26"),
        vec!["vp-geo-release".to_string()]
    );
}
