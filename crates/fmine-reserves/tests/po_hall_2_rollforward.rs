//! `BD-222` (`PO-HALL-2`, `G-HALL-1`, `G-HALL-3`, `G-HALL-5`, `INV-002`, `INV-003`)
//! known-answer, permutation, property, and authority-ledger tests for `fmine-reserves`.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;

use fmine_claim::{Confidentiality, LabelRegistry};
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_ledger::l0::L0Ledger;
use fmine_reserves::RESERVE_DISCLOSURE_CLAIM;
use fmine_reserves::ledger::{
    ReservesChange, ReservesRecord, commit, current_cp_act, current_statement, statement_history,
};
use fmine_reserves::register::{
    ClassificationDecision, ClassificationLabel, CompetentPersonAct, DateYmd, DryTonnes,
    EstimateStatement, ExactQuantity, ExactRatio, IssuerReserveRow, Item22Treatment, MetalStage,
    MetalUnit, PointOfReference, ProcessInventoryInclusion, ProcessRoute, QpRelationship,
    ReserveClass, ResourceClass, ResourceInclusion, SnapshotTriple, SourceKind, StatementKind,
    StatementRow, guard_no_software_classification, guard_public_render,
    verify_statement_cp_coverage,
};
use fmine_reserves::rollforward::{
    FactorSpec, ReserveReplacementDef, RollForwardDriver, RollForwardDriverKind,
    compute_reserve_replacement, reconcile_statements, shapley_decompose_factors,
};

fn d32(seed: &[u8]) -> Digest32 {
    blake3_hash(seed)
}

fn sample_cp_act(act_id: &str, deposit_id: &str, date: DateYmd) -> CompetentPersonAct {
    CompetentPersonAct {
        act_id: act_id.to_string(),
        person_ref: "QP-SME-4012".to_string(),
        rpo_membership: "SME Registered Member #4012".to_string(),
        relevant_experience_doc: "DOC-EXP-2026-01".to_string(),
        scope_deposit_id: deposit_id.to_string(),
        decisions: vec![
            ClassificationDecision {
                domain: "OXIDE-PIT".to_string(),
                assigned_class: ClassificationLabel::Reserve(ReserveClass::Proved),
                rationale: "Dense 25m infill drilling and 6-year reconciled pit history"
                    .to_string(),
                support_pack_ref: "SPK-2026-OX".to_string(),
            },
            ClassificationDecision {
                domain: "SULPHIDE-PIT".to_string(),
                assigned_class: ClassificationLabel::Reserve(ReserveClass::Probable),
                rationale: "50m drilling spacing with metallurgical autoclave testwork".to_string(),
                support_pack_ref: "SPK-2026-SUL".to_string(),
            },
        ],
        support_pack_ref: "SPK-2026-MAIN".to_string(),
        signature_digest: d32(format!("sig:{act_id}").as_bytes()),
        date,
    }
}

#[allow(clippy::too_many_arguments)]
fn sample_statement(
    stmt_id: &str,
    deposit_id: &str,
    date: DateYmd,
    oxide_oz: i64,
    sulphide_oz: i64,
    cp_act_id: &str,
    mnpi: Confidentiality,
    supersedes: Option<String>,
) -> EstimateStatement {
    EstimateStatement {
        statement_id: stmt_id.to_string(),
        deposit_id: deposit_id.to_string(),
        effective_date: date,
        kind: StatementKind::Reserve,
        snapshot: SnapshotTriple {
            evidence_cut: d32(format!("ev:{stmt_id}").as_bytes()),
            spec_hash: d32(format!("spec:{stmt_id}").as_bytes()),
            projection_receipt_hashes: vec![d32(format!("proj:{stmt_id}").as_bytes())],
        },
        process_inventory: ProcessInventoryInclusion::Excluded,
        price_deck_ref: "DECK-AU-1400-2025".to_string(),
        cutoffs: Vec::new(),
        ownership_share: ExactRatio::new(615, 1000).expect("share"),
        resource_inclusion: ResourceInclusion::Exclusive,
        qp_relationship: QpRelationship::Employee,
        item22: Item22Treatment::ProducingIssuerExemption,
        rows: vec![
            StatementRow {
                row_id: "ROW-OX".to_string(),
                domain: "OXIDE-PIT".to_string(),
                source: SourceKind::InSituOpenPit,
                route: Some(ProcessRoute::HeapLeach),
                point_of_reference: PointOfReference::RomAtCrusher,
                metal_stage: MetalStage::Contained,
                tonnes: Some(DryTonnes::new(ExactRatio::from_i64(12_000_000)).expect("t")),
                class: ClassificationLabel::Reserve(ReserveClass::Proved),
                metal: "Au".to_string(),
                metal_qty: ExactQuantity::new(ExactRatio::from_i64(oxide_oz), MetalUnit::TroyOz),
                co_metals: Vec::new(),
            },
            StatementRow {
                row_id: "ROW-SUL".to_string(),
                domain: "SULPHIDE-PIT".to_string(),
                source: SourceKind::InSituOpenPit,
                route: Some(ProcessRoute::Autoclave),
                point_of_reference: PointOfReference::PlantFeed,
                metal_stage: MetalStage::Contained,
                tonnes: Some(DryTonnes::new(ExactRatio::from_i64(38_000_000)).expect("t")),
                class: ClassificationLabel::Reserve(ReserveClass::Probable),
                metal: "Au".to_string(),
                metal_qty: ExactQuantity::new(ExactRatio::from_i64(sulphide_oz), MetalUnit::TroyOz),
                co_metals: Vec::new(),
            },
        ],
        cp_acts: vec![cp_act_id.to_string()],
        mnpi,
        supersedes,
    }
}

/// Enumerates all 24 permutations of `[0, 1, 2, 3]` deterministically.
fn all_permutations_4() -> Vec<[usize; 4]> {
    let mut out = Vec::with_capacity(24);
    for a in 0..4 {
        for b in 0..4 {
            if b == a {
                continue;
            }
            for c in 0..4 {
                if c == a || c == b {
                    continue;
                }
                let d = 6 - a - b - c;
                out.push([a, b, c, d]);
            }
        }
    }
    out
}

/// PO-HALL-2: multi-factor Shapley attribution and full statement-to-statement reconciliation sum
/// EXACTLY with zero closure gap and remain bit-identically invariant across ALL 24 (4!) factor
/// permutations and reversed driver orderings!
#[test]
fn test_po_hall_2_shapley_and_reconciliation_exact_and_permutation_invariant() {
    let d_open = DateYmd::new(2024, 12, 31).expect("open date");
    let d_close = DateYmd::new(2025, 12, 31).expect("close date");
    let opening = sample_statement(
        "STMT-2024",
        "DEP-CARLIN-SYN",
        d_open,
        1_000_000,
        4_000_000,
        "CPA-2024",
        Confidentiality::public(),
        None,
    );
    // Opening total = 5,000,000 toz.
    // Suppose mined depletion = -400,000 toz, leaving pre-revaluation base = 4,600,000 toz.
    // Then 4 interacting factors (ModelUpdate, PriceDeckAndCost, CutoffChange, OwnershipChange)
    // move the post-depletion base from 4,600,000 toz to 5,360,000 toz (+760,000 toz net additions):
    // Reserve replacement (NetAdditionsOverDepletion) = 760,000 / 400,000 = 19/10 = 190% EXACT!
    let closing = sample_statement(
        "STMT-2025",
        "DEP-CARLIN-SYN",
        d_close,
        1_160_000,
        4_200_000,
        "CPA-2025",
        Confidentiality::public(),
        Some("STMT-2024".to_string()),
    );

    let base_factors = [
        FactorSpec {
            driver_id: "DRV-MODEL".to_string(),
            kind: RollForwardDriverKind::ModelUpdate,
            note: "Infill drilling and updated variography".to_string(),
        },
        FactorSpec {
            driver_id: "DRV-DECK".to_string(),
            kind: RollForwardDriverKind::PriceDeckAndCost,
            note: "Gold reserve price $1,400 -> $1,500/oz".to_string(),
        },
        FactorSpec {
            driver_id: "DRV-CUTOFF".to_string(),
            kind: RollForwardDriverKind::CutoffChange,
            note: "Autoclave cut-off optimization".to_string(),
        },
        FactorSpec {
            driver_id: "DRV-OWNER".to_string(),
            kind: RollForwardDriverKind::OwnershipChange,
            note: "Boundary swap interest adjustment".to_string(),
        },
    ];

    // Non-linear interacting 4-factor lattice (2^4 = 16 states) with genuine interaction terms!
    // Base v(0000) = 4,600,000; full v(1111) = 5,360,000 (delta = +760,000 toz).
    let state_value_fn = |m: bool, p: bool, c: bool, o: bool| -> i128 {
        let mut v = 4_600_000_i128;
        if m {
            v += 300_000;
        }
        if p {
            v += 240_000;
        }
        if c {
            v += 60_000;
        }
        if o {
            v += 40_000;
        }
        // Pairwise and higher-order interaction synergies (making naive sequential orderings disagree!).
        if m && p {
            v += 72_000;
        }
        if p && c {
            v += 30_000;
        }
        if m && c && o {
            v += 18_000;
        }
        v
    };

    let build_lattice = |perm: [usize; 4]| -> (Vec<FactorSpec>, BTreeMap<u8, ExactQuantity>) {
        let specs: Vec<FactorSpec> = perm.iter().map(|&idx| base_factors[idx].clone()).collect();
        let mut map = BTreeMap::new();
        for mask in 0u8..16 {
            let mut flags = [false; 4];
            for bit_pos in 0..4 {
                if (mask & (1u8 << bit_pos)) != 0 {
                    flags[perm[bit_pos]] = true;
                }
            }
            let val = state_value_fn(flags[0], flags[1], flags[2], flags[3]);
            map.insert(
                mask,
                ExactQuantity::new(ExactRatio::from_int(val).expect("val"), MetalUnit::TroyOz),
            );
        }
        (specs, map)
    };

    let depletion = RollForwardDriver {
        driver_id: "DRV-DEPL".to_string(),
        kind: RollForwardDriverKind::Depletion,
        metal_delta: ExactQuantity::new(ExactRatio::from_i64(-400_000), MetalUnit::TroyOz),
        tonnage_delta: Some(ExactRatio::from_i64(-3_200_000)),
        note: "FY2025 mined depletion".to_string(),
        evidence_digest: d32(b"touchstone:depletion:2025"),
    };

    let mut reference_rec = None;
    for perm in all_permutations_4() {
        let (perm_specs, perm_lattice) = build_lattice(perm);
        let mut drivers = shapley_decompose_factors(&perm_specs, &perm_lattice, MetalUnit::TroyOz)
            .expect("shapley");
        drivers.push(depletion.clone());

        // Forward and reversed driver order MUST yield identical StatementReconciliation & digest!
        let rec_fwd = reconcile_statements(&opening, &closing, "Au", MetalUnit::TroyOz, &drivers)
            .expect("reconcile fwd");
        let mut rev_drivers = drivers.clone();
        rev_drivers.reverse();
        let rec_rev =
            reconcile_statements(&opening, &closing, "Au", MetalUnit::TroyOz, &rev_drivers)
                .expect("reconcile rev");

        assert_eq!(rec_fwd, rec_rev);
        assert!(rec_fwd.closure_gap.is_zero());
        assert_eq!(rec_fwd.net_change.amount, ExactRatio::from_i64(360_000));

        // Exact hand-worked Shapley values:
        // Model:  300,000 + 72,000/2 + 18,000/3 = 342,000
        // Deck:   240,000 + 72,000/2 + 30,000/2 = 291,000
        // Cutoff:  60,000 + 30,000/2 + 18,000/3 =  81,000
        // Owner:   40,000 + 18,000/3            =  46,000
        // Sum = 342,000 + 291,000 + 81,000 + 46,000 = 760,000 EXACT!
        assert_eq!(
            rec_fwd.delta_for_kind(RollForwardDriverKind::ModelUpdate),
            ExactRatio::from_i64(342_000)
        );
        assert_eq!(
            rec_fwd.delta_for_kind(RollForwardDriverKind::PriceDeckAndCost),
            ExactRatio::from_i64(291_000)
        );
        assert_eq!(
            rec_fwd.delta_for_kind(RollForwardDriverKind::CutoffChange),
            ExactRatio::from_i64(81_000)
        );
        assert_eq!(
            rec_fwd.delta_for_kind(RollForwardDriverKind::OwnershipChange),
            ExactRatio::from_i64(46_000)
        );

        let rrr_net =
            compute_reserve_replacement(&rec_fwd, ReserveReplacementDef::NetAdditionsOverDepletion)
                .expect("rrr net");
        assert_eq!(rrr_net, ExactRatio::new(19, 10).expect("190%"));

        if let Some(ref first) = reference_rec {
            assert_eq!(
                first, &rec_fwd,
                "permutation {perm:?} changed reconciliation or BLAKE3 digest!"
            );
        } else {
            reference_rec = Some(rec_fwd);
        }
    }
}

/// PO-HALL-2 property test: 200 seeded random reconciliations with exact fractional rational
/// tonnages/deltas sum with ZERO residual and produce identical results under shuffled driver orders.
#[test]
fn test_po_hall_2_seeded_property_200_reconciliations_exact_and_order_independent() {
    let mut rng = PhiloxStream::new(RngKey {
        seed_root: 202_6222,
        partition: 0x4841_4C4C, // "HALL"
        domain: 1,
        var_group: 1,
        realization: 0,
        brick: 0,
    });
    let all_kinds = [
        RollForwardDriverKind::Depletion,
        RollForwardDriverKind::ModelUpdate,
        RollForwardDriverKind::PriceDeckAndCost,
        RollForwardDriverKind::CutoffChange,
        RollForwardDriverKind::ClassConversion,
        RollForwardDriverKind::AcquisitionDivestment,
        RollForwardDriverKind::OwnershipChange,
    ];
    let d_open = DateYmd::new(2024, 12, 31).expect("d1");
    let d_close = DateYmd::new(2025, 12, 31).expect("d2");

    for case in 0..200 {
        let open_ox = 500_000 + (rng.next_u64() % 500_000) as i64;
        let open_sul = 1_000_000 + (rng.next_u64() % 1_000_000) as i64;
        let opening = sample_statement(
            &format!("STMT-OPEN-{case:03}"),
            "DEP-PROP",
            d_open,
            open_ox,
            open_sul,
            "CPA-1",
            Confidentiality::public(),
            None,
        );

        let mut drivers = Vec::new();
        let mut net_delta = ExactRatio::zero();
        for (idx, &kind) in all_kinds.iter().enumerate() {
            // Rational delta in exact 1/12-oz increments (tests non-binary rational denominators!).
            let signed_raw = if kind == RollForwardDriverKind::Depletion {
                -((10_000 + (rng.next_u64() % 90_000)) as i128)
            } else {
                ((rng.next_u64() % 200_000) as i128) - 80_000
            };
            let delta = ExactRatio::new(signed_raw, 12).expect("rat");
            net_delta = net_delta.checked_add(delta).expect("add");
            drivers.push(RollForwardDriver {
                driver_id: format!("D-{case:03}-{idx}"),
                kind,
                metal_delta: ExactQuantity::new(delta, MetalUnit::TroyOz),
                tonnage_delta: None,
                note: format!("driver {idx}"),
                evidence_digest: d32(format!("ev:{case}:{idx}").as_bytes()),
            });
        }

        let open_total = ExactRatio::from_i64(open_ox + open_sul);
        let close_total = open_total.checked_add(net_delta).expect("close");
        let mut closing = sample_statement(
            &format!("STMT-CLOSE-{case:03}"),
            "DEP-PROP",
            d_close,
            0,
            0,
            "CPA-2",
            Confidentiality::public(),
            Some(format!("STMT-OPEN-{case:03}")),
        );
        closing.rows[0].metal_qty = ExactQuantity::new(close_total, MetalUnit::TroyOz);
        closing.rows[1].metal_qty = ExactQuantity::zero(MetalUnit::TroyOz);

        let rec_a = reconcile_statements(&opening, &closing, "Au", MetalUnit::TroyOz, &drivers)
            .expect("rec a");

        // Deterministic Fisher-Yates shuffle of drivers.
        let mut shuffled = drivers.clone();
        for i in (1..shuffled.len()).rev() {
            let j = (rng.next_u64() as usize) % (i + 1);
            shuffled.swap(i, j);
        }
        let rec_b = reconcile_statements(&opening, &closing, "Au", MetalUnit::TroyOz, &shuffled)
            .expect("rec b");

        assert_eq!(rec_a, rec_b);
        assert!(rec_a.closure_gap.is_zero());
        assert_eq!(rec_a.digest, rec_b.digest);
    }
}

/// Refusal tests: non-zero closure gap (`FMINE-REF-101`), unit mismatch (`FMINE-REF-105`),
/// and zero depletion (`FMINE-REF-109`).
#[test]
fn test_po_hall_2_refuses_closure_gap_unit_mismatch_and_zero_depletion() {
    let d_open = DateYmd::new(2024, 12, 31).expect("d1");
    let d_close = DateYmd::new(2025, 12, 31).expect("d2");
    let opening = sample_statement(
        "S-1",
        "DEP-1",
        d_open,
        100_000,
        200_000,
        "CPA-1",
        Confidentiality::public(),
        None,
    );
    let closing = sample_statement(
        "S-2",
        "DEP-1",
        d_close,
        110_000,
        200_000,
        "CPA-2",
        Confidentiality::public(),
        Some("S-1".to_string()),
    );

    // 1. Closure gap of even 1/1000 oz is refused with FMINE-REF-101 (never plugs!).
    let off_driver = RollForwardDriver {
        driver_id: "D-OFF".to_string(),
        kind: RollForwardDriverKind::ModelUpdate,
        metal_delta: ExactQuantity::new(
            ExactRatio::new(9_999_999, 1_000).expect("r"),
            MetalUnit::TroyOz,
        ),
        tonnage_delta: None,
        note: "short by 0.001 oz".to_string(),
        evidence_digest: d32(b"off"),
    };
    let err_gap = reconcile_statements(&opening, &closing, "Au", MetalUnit::TroyOz, &[off_driver])
        .expect_err("closure gap must refuse");
    assert_eq!(err_gap.to_refusal().code, "FMINE-REF-101");

    // 2. Unit mismatch (Kilogram driver on TroyOz statements) refuses with FMINE-REF-105.
    let wrong_unit = RollForwardDriver {
        driver_id: "D-KG".to_string(),
        kind: RollForwardDriverKind::ModelUpdate,
        metal_delta: ExactQuantity::new(ExactRatio::from_i64(10_000), MetalUnit::Kilogram),
        tonnage_delta: None,
        note: "wrong unit".to_string(),
        evidence_digest: d32(b"kg"),
    };
    let err_unit = reconcile_statements(&opening, &closing, "Au", MetalUnit::TroyOz, &[wrong_unit])
        .expect_err("unit mismatch refused");
    assert_eq!(err_unit.to_refusal().code, "FMINE-REF-105");

    // 3. Zero depletion in reserve replacement refuses with FMINE-REF-109 (no div-by-zero).
    let exact_add = RollForwardDriver {
        driver_id: "D-ADD".to_string(),
        kind: RollForwardDriverKind::ModelUpdate,
        metal_delta: ExactQuantity::new(ExactRatio::from_i64(10_000), MetalUnit::TroyOz),
        tonnage_delta: None,
        note: "addition only, zero depletion".to_string(),
        evidence_digest: d32(b"add"),
    };
    let rec_no_depl = reconcile_statements(
        &opening,
        &closing,
        "Au",
        MetalUnit::TroyOz,
        std::slice::from_ref(&exact_add),
    )
    .expect("reconciles");
    assert_eq!(
        compute_reserve_replacement(
            &rec_no_depl,
            ReserveReplacementDef::NetAdditionsOverDepletion
        )
        .expect_err("zero depletion refused")
        .to_refusal()
        .code,
        "FMINE-REF-109"
    );

    // 4. ExactRatio::from_int(i128::MIN) refused (negation / canonical wire closure).
    assert!(ExactRatio::from_int(i128::MIN).is_err());

    // 5. Mixing Contained and Recoverable rows in total_metal or across opening/closing refuses FMINE-REF-105.
    let mut mixed_stmt = closing.clone();
    mixed_stmt.rows[1].metal_stage = MetalStage::Recoverable {
        card_ref: "CARD-AUTOCLAVE".to_string(),
    };
    assert_eq!(
        mixed_stmt
            .total_metal("Au", MetalUnit::TroyOz)
            .expect_err("mixed stages refused")
            .to_refusal()
            .code,
        "FMINE-REF-105"
    );
    let mut all_recov = closing;
    for r in &mut all_recov.rows {
        r.metal_stage = MetalStage::Recoverable {
            card_ref: "CARD-AUTOCLAVE".to_string(),
        };
    }
    assert_eq!(
        reconcile_statements(&opening, &all_recov, "Au", MetalUnit::TroyOz, &[exact_add])
            .expect_err("contained vs recoverable reconciliation refused")
            .to_refusal()
            .code,
        "FMINE-REF-105"
    );
}

/// Tests G-HALL-1, G-HALL-3, G-HALL-5, INV-002, INV-003, canonical round-trip, ProcessInventory
/// None tonnes (Porgera), IssuerReserveRow separation, and L0Ledger `reserves_law` enforcement.
#[test]
fn test_g_hall_3_cp_act_ledger_law_inv_002_and_g_hall_5_guards() {
    const { assert!(!RESERVE_DISCLOSURE_CLAIM) };
    assert_eq!(
        guard_no_software_classification("kriging efficiency threshold")
            .to_refusal()
            .code,
        "FMINE-REF-109"
    );

    let d1 = DateYmd::new(2025, 12, 31).expect("date");
    let cp_act = sample_cp_act("CPA-2025", "DEP-PV-SYN", d1);
    assert!(!cp_act.reserve_disclosure_claim());

    // Canonical CPAC round-trip.
    let cp_bytes = cp_act.canonical_bytes().expect("encode cp");
    assert_eq!(
        CompetentPersonAct::decode_canonical(&cp_bytes).expect("decode cp"),
        cp_act
    );

    let reg = LabelRegistry::new(["pv_jv"], ["W-RES-26"]).expect("reg");
    let wall = reg.wall("W-RES-26").expect("wall");
    let mnpi_stmt = sample_statement(
        "STMT-2025",
        "DEP-PV-SYN",
        d1,
        500_000,
        1_200_000,
        "CPA-2025",
        Confidentiality::mnpi(wall),
        None,
    );
    assert!(!mnpi_stmt.reserve_disclosure_claim());

    // Canonical ESTM round-trip (including MNPI confidentiality label!).
    let stmt_bytes = mnpi_stmt.canonical_bytes().expect("encode stmt");
    assert_eq!(
        EstimateStatement::decode_canonical(&stmt_bytes).expect("decode stmt"),
        mnpi_stmt
    );

    // G-HALL-5: non-public statement refused at public renderer boundary (FMINE-REF-301, exit 7).
    let g5_err = guard_public_render(&mnpi_stmt, false).expect_err("mnpi refused");
    assert_eq!(
        (g5_err.to_refusal().code, g5_err.to_refusal().exit_code),
        ("FMINE-REF-301", 7)
    );

    // Authority-ledger `reserves_law` enforces G-HALL-3 at commit time:
    let mut ledger = L0Ledger::new();
    let lease = ledger
        .create_cell("cell-hallmark-1", "writer-1")
        .expect("cell");

    // 1. Committing EstimateStatement WITHOUT its CompetentPersonAct is REFUSED!
    assert!(
        commit(
            &mut ledger,
            &lease,
            &[ReservesChange::Put(ReservesRecord::EstimateStatement(
                mnpi_stmt.clone()
            ))],
        )
        .is_err()
    );

    // 2. Committing CompetentPersonAct + covering EstimateStatement in one batch SUCCEEDS!
    commit(
        &mut ledger,
        &lease,
        &[
            ReservesChange::Put(ReservesRecord::CompetentPersonAct(cp_act.clone())),
            ReservesChange::Put(ReservesRecord::EstimateStatement(mnpi_stmt.clone())),
        ],
    )
    .expect("commit cp + stmt");
    assert_eq!(
        current_cp_act(&ledger, "cell-hallmark-1", "CPA-2025").expect("read cp"),
        Some(cp_act.clone())
    );
    assert_eq!(
        current_statement(&ledger, "cell-hallmark-1", "STMT-2025").expect("read stmt"),
        Some(mnpi_stmt.clone())
    );

    // 3. Supersede preserves history (INV-003) and transitions MNPI -> Public once released.
    let mut pub_stmt = mnpi_stmt.clone();
    pub_stmt.mnpi = Confidentiality::public();
    commit(
        &mut ledger,
        &lease,
        &[ReservesChange::Supersede {
            record: ReservesRecord::EstimateStatement(pub_stmt.clone()),
            reason: "Published in FY2025 AIF".to_string(),
        }],
    )
    .expect("supersede to public");
    assert_eq!(
        statement_history(&ledger, "cell-hallmark-1", "STMT-2025")
            .expect("hist")
            .len(),
        2
    );
    guard_public_render(&pub_stmt, false).expect("public statement renders");
    assert_eq!(
        guard_public_render(&pub_stmt, true)
            .expect_err("internal sensitivity block refused")
            .to_refusal()
            .code,
        "FMINE-REF-301"
    );

    // 4. Uncovered domain/class row refused by verify_statement_cp_coverage (FMINE-REF-304).
    let mut uncovered = pub_stmt.clone();
    uncovered.rows.push(StatementRow {
        row_id: "ROW-UNCOVERED".to_string(),
        domain: "DEEP-UG".to_string(),
        source: SourceKind::InSituUnderground,
        route: Some(ProcessRoute::Mill),
        point_of_reference: PointOfReference::PlantFeed,
        metal_stage: MetalStage::Contained,
        tonnes: Some(DryTonnes::new(ExactRatio::from_i64(500_000)).expect("t")),
        class: ClassificationLabel::Reserve(ReserveClass::Probable),
        metal: "Au".to_string(),
        metal_qty: ExactQuantity::new(ExactRatio::from_i64(50_000), MetalUnit::TroyOz),
        co_metals: Vec::new(),
    });
    let mut acts_map = BTreeMap::new();
    acts_map.insert(cp_act.act_id.clone(), cp_act.clone());
    assert_eq!(
        verify_statement_cp_coverage(&uncovered, &acts_map)
            .expect_err("uncovered row refused")
            .to_refusal()
            .code,
        "FMINE-REF-304"
    );

    // 4b. Superseding CompetentPersonAct to drop an existing signed classification is refused by reserves_law!
    let mut stripped_act = cp_act;
    stripped_act.decisions.pop();
    assert!(
        commit(
            &mut ledger,
            &lease,
            &[ReservesChange::Supersede {
                record: ReservesRecord::CompetentPersonAct(stripped_act),
                reason: "attempted decision strip".to_string(),
            }],
        )
        .is_err()
    );

    // 4c. Cross-deposit `supersedes` is refused by reserves_law!
    let other_cp = sample_cp_act("CPA-OTHER", "DEP-OTHER", d1);
    let cross_stmt = sample_statement(
        "STMT-OTHER",
        "DEP-OTHER",
        d1,
        100_000,
        200_000,
        "CPA-OTHER",
        Confidentiality::public(),
        Some("STMT-2025".to_string()),
    );
    assert!(
        commit(
            &mut ledger,
            &lease,
            &[
                ReservesChange::Put(ReservesRecord::CompetentPersonAct(other_cp)),
                ReservesChange::Put(ReservesRecord::EstimateStatement(cross_stmt)),
            ],
        )
        .is_err()
    );

    // 4d. Zero dry rock tonnes with positive metal is physically impossible and refused!
    let mut zero_tonnes_stmt = pub_stmt.clone();
    zero_tonnes_stmt.rows[0].tonnes = Some(DryTonnes::zero());
    assert!(zero_tonnes_stmt.validate().is_err());

    // 5. ProcessInventory allows tonnes == None (Porgera 102 koz) ONLY when ProcessInventoryInclusion::Included.
    let mut pi_stmt = pub_stmt;
    pi_stmt.process_inventory = ProcessInventoryInclusion::Included;
    pi_stmt.rows[0] = StatementRow {
        row_id: "ROW-PI".to_string(),
        domain: "OXIDE-PIT".to_string(),
        source: SourceKind::ProcessInventory,
        route: Some(ProcessRoute::Mill),
        point_of_reference: PointOfReference::PlantFeed,
        metal_stage: MetalStage::Recoverable {
            card_ref: "CARD-MILL-01".to_string(),
        },
        tonnes: None,
        class: ClassificationLabel::Reserve(ReserveClass::Proved),
        metal: "Au".to_string(),
        metal_qty: ExactQuantity::new(ExactRatio::from_i64(102_000), MetalUnit::TroyOz),
        co_metals: Vec::new(),
    };
    pi_stmt
        .validate()
        .expect("ProcessInventory None tonnes valid");
    pi_stmt.process_inventory = ProcessInventoryInclusion::Excluded;
    assert!(pi_stmt.validate().is_err());

    // 6. Resource class in Reserve statement is refused; IssuerReserveRow validates independently.
    let mut bad_class = pi_stmt;
    bad_class.process_inventory = ProcessInventoryInclusion::Included;
    bad_class.rows[0].class = ClassificationLabel::Resource(ResourceClass::Measured);
    assert!(bad_class.validate().is_err());

    let issuer_row = IssuerReserveRow {
        issuer: "barrick".to_string(),
        deposit_id: "pueblo_viejo".to_string(),
        filing_vintage: "FY2025-AIF".to_string(),
        price_deck_ref: "AU-1400".to_string(),
        effective_date: d1,
        metal: "Au".to_string(),
        quantity: ExactQuantity::new(ExactRatio::from_i64(7_900_000), MetalUnit::TroyOz),
        source_sha256: d32(b"barrick-aif-2025"),
        locator: "AIF-2025:p.42".to_string(),
    };
    issuer_row.validate().expect("issuer assertion row valid");
}
