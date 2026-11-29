//! `BD-293` (`PO-HALL-1`, `G-HALL-2`, `G-HALL-3`, `G-HALL-4`, `G-HALL-5`, `INV-002`):
//! Exact Parity & guard verification for multi-metal [`StatementRow`]s (per-row `point_of_reference`,
//! `route`, `metal_stage`, `co_metals`), statement attributes, and exact two-significant-digit
//! rendering matching the published Pueblo Viejo February 2026 Reserves and Resources tables
//! (`FACT`, E251, E252, E261, E262; PV TR p.208, p.212–213) from unrounded internal rows.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;

use fmine_claim::{Confidentiality, LabelRegistry};
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_reserves::RESERVE_DISCLOSURE_CLAIM;
use fmine_reserves::register::{
    ClassificationDecision, ClassificationLabel, CoMetalEntry, CompetentPersonAct, CutoffSpec,
    DateYmd, DryTonnes, EstimateStatement, ExactQuantity, ExactRatio, Item22Treatment, MetalStage,
    MetalUnit, PointOfReference, ProcessInventoryInclusion, ProcessRoute, QpRelationship,
    ReserveClass, ResourceClass, ResourceInclusion, SnapshotTriple, SourceKind, StatementKind,
    StatementRow,
};
use fmine_reserves::render::{
    DRAFT_STANDARD_BANNER, DisclosureCode, NumberRounding, OwnershipBasis, RenderLane,
    RoundingMode, TableRenderSpec, TableRoundingRule, render_statement_table,
};

fn d32(seed: &[u8]) -> Digest32 {
    blake3_hash(seed)
}

fn pv_reserve_cp_act() -> CompetentPersonAct {
    CompetentPersonAct {
        act_id: "CPA-PV-2025-RES".to_string(),
        person_ref: "QP-PV-RES-SYN".to_string(),
        rpo_membership: "P.Eng. (Employee QP)".to_string(),
        relevant_experience_doc: "DOC-PV-QP-2026".to_string(),
        scope_deposit_id: "pueblo_viejo".to_string(),
        decisions: vec![
            ClassificationDecision {
                domain: "PV-OPEN-PIT".to_string(),
                assigned_class: ClassificationLabel::Reserve(ReserveClass::Proved),
                rationale: "Quarterly +/-15% at 90% heuristic consulted; QP assigned Proved (E263)"
                    .to_string(),
                support_pack_ref: "SPK-PV-2025-PIT".to_string(),
            },
            ClassificationDecision {
                domain: "PV-OPEN-PIT".to_string(),
                assigned_class: ClassificationLabel::Reserve(ReserveClass::Probable),
                rationale: "Annual +/-15% at 90% heuristic consulted; QP assigned Probable (E263)"
                    .to_string(),
                support_pack_ref: "SPK-PV-2025-PIT".to_string(),
            },
            ClassificationDecision {
                domain: "PV-STOCKPILES".to_string(),
                assigned_class: ClassificationLabel::Reserve(ReserveClass::Probable),
                rationale: "Stockpiles classified Probable only (no Proven; E252)".to_string(),
                support_pack_ref: "SPK-PV-2025-SP".to_string(),
            },
        ],
        support_pack_ref: "SPK-PV-2025-RES".to_string(),
        signature_digest: d32(b"sig:pv-2025-reserves"),
        date: DateYmd::new(2026, 2, 27).expect("date"),
    }
}

fn pv_resource_cp_act() -> CompetentPersonAct {
    CompetentPersonAct {
        act_id: "CPA-PV-2025-MR".to_string(),
        person_ref: "QP-PV-MR-SYN".to_string(),
        rpo_membership: "P.Geo. (Employee QP)".to_string(),
        relevant_experience_doc: "DOC-PV-QP-MR-2026".to_string(),
        scope_deposit_id: "pueblo_viejo".to_string(),
        decisions: vec![
            ClassificationDecision {
                domain: "PV-DEPOSIT".to_string(),
                assigned_class: ClassificationLabel::Resource(ResourceClass::Measured),
                rationale: "QP assigned Measured resource".to_string(),
                support_pack_ref: "SPK-PV-2025-MR".to_string(),
            },
            ClassificationDecision {
                domain: "PV-DEPOSIT".to_string(),
                assigned_class: ClassificationLabel::Resource(ResourceClass::Indicated),
                rationale: "QP assigned Indicated resource (incl. stockpiles)".to_string(),
                support_pack_ref: "SPK-PV-2025-MR".to_string(),
            },
            ClassificationDecision {
                domain: "PV-DEPOSIT".to_string(),
                assigned_class: ClassificationLabel::Resource(ResourceClass::Inferred),
                rationale: "QP assigned Inferred resource (+/-30% heuristic consulted; E263)"
                    .to_string(),
                support_pack_ref: "SPK-PV-2025-MR".to_string(),
            },
        ],
        support_pack_ref: "SPK-PV-2025-MR".to_string(),
        signature_digest: d32(b"sig:pv-2025-resources"),
        date: DateYmd::new(2026, 2, 27).expect("date"),
    }
}

/// Builds Pueblo Viejo's 2026 Mineral Reserves statement (100% project basis; Barrick 60% / Newmont 40%;
/// effective 31 Dec 2025; $1,500 Au / $21 Ag; ROM delivered to primary crushing facilities;
/// ProcessInventory Excluded; FlotationPox conservative route; FACT E251, E252, E261, E262).
fn pv_2026_reserves_statement() -> EstimateStatement {
    EstimateStatement {
        statement_id: "PV-RES-2025-12-31".to_string(),
        deposit_id: "pueblo_viejo".to_string(),
        effective_date: DateYmd::new(2025, 12, 31).expect("date"),
        kind: StatementKind::Reserve,
        snapshot: SnapshotTriple {
            evidence_cut: d32(b"pv-2025-evidence-cut"),
            spec_hash: d32(b"pv-2025-reserve-spec"),
            projection_receipt_hashes: vec![d32(b"pv-2025-proj-receipt")],
        },
        process_inventory: ProcessInventoryInclusion::Excluded,
        price_deck_ref: "PV-RES-AU1500-AG21-2025".to_string(),
        cutoffs: vec![CutoffSpec {
            domain: "PV-OPEN-PIT".to_string(),
            metal: "AuEq".to_string(),
            value: ExactRatio::new(117, 100).expect("cog"),
            unit: "g/t".to_string(),
            basis_note:
                "AuEq cut-off 1.17-1.29 g/t, Flotation+POX conservative route (PV TR p.206, p.218)"
                    .to_string(),
        }],
        ownership_share: ExactRatio::new(60, 100).expect("60% Barrick in PVD"),
        resource_inclusion: ResourceInclusion::Inclusive,
        qp_relationship: QpRelationship::Employee,
        item22: Item22Treatment::ProducingIssuerExemption,
        rows: vec![
            // Unrounded internal rows consistent with PV TR p.213 (100% basis):
            // Open pit Proven: 89.1 Mt, 6.368 Moz Au (2.223 g/t -> "2.22"), 34.400 Moz Ag (12.01 g/t)
            StatementRow {
                row_id: "PV-OP-PROVED".to_string(),
                domain: "PV-OPEN-PIT".to_string(),
                source: SourceKind::InSituOpenPit,
                route: Some(ProcessRoute::FlotationPox),
                point_of_reference: PointOfReference::RomAtCrusher,
                metal_stage: MetalStage::Contained,
                tonnes: Some(DryTonnes::new(ExactRatio::from_i64(89_100_000)).expect("t")),
                class: ClassificationLabel::Reserve(ReserveClass::Proved),
                metal: "Au".to_string(),
                metal_qty: ExactQuantity::new(ExactRatio::from_i64(6_368_000), MetalUnit::TroyOz),
                co_metals: vec![CoMetalEntry {
                    metal: "Ag".to_string(),
                    metal_qty: ExactQuantity::new(
                        ExactRatio::from_i64(34_400_000),
                        MetalUnit::TroyOz,
                    ),
                }],
            },
            // Open pit Probable: 129.0 Mt -> "130", 8.096 Moz Au -> "8.1" (1.952 -> "1.95"),
            // 48.027 Moz Ag -> "48" (11.580 -> "11.58")
            StatementRow {
                row_id: "PV-OP-PROBABLE".to_string(),
                domain: "PV-OPEN-PIT".to_string(),
                source: SourceKind::InSituOpenPit,
                route: Some(ProcessRoute::FlotationPox),
                point_of_reference: PointOfReference::RomAtCrusher,
                metal_stage: MetalStage::Contained,
                tonnes: Some(DryTonnes::new(ExactRatio::from_i64(129_000_000)).expect("t")),
                class: ClassificationLabel::Reserve(ReserveClass::Probable),
                metal: "Au".to_string(),
                metal_qty: ExactQuantity::new(ExactRatio::from_i64(8_096_000), MetalUnit::TroyOz),
                co_metals: vec![CoMetalEntry {
                    metal: "Ag".to_string(),
                    metal_qty: ExactQuantity::new(
                        ExactRatio::from_i64(48_027_000),
                        MetalUnit::TroyOz,
                    ),
                }],
            },
            // Stockpiles Probable (no Proven): 91.6 Mt -> "92", 6.017 Moz Au -> "6.0" (2.043 -> "2.04"),
            // 40.023 Moz Ag -> "40" (13.590 -> "13.59")
            StatementRow {
                row_id: "PV-SP-PROBABLE".to_string(),
                domain: "PV-STOCKPILES".to_string(),
                source: SourceKind::Stockpile,
                route: Some(ProcessRoute::FlotationPox),
                point_of_reference: PointOfReference::RomAtCrusher,
                metal_stage: MetalStage::Contained,
                tonnes: Some(DryTonnes::new(ExactRatio::from_i64(91_600_000)).expect("t")),
                class: ClassificationLabel::Reserve(ReserveClass::Probable),
                metal: "Au".to_string(),
                metal_qty: ExactQuantity::new(ExactRatio::from_i64(6_017_000), MetalUnit::TroyOz),
                co_metals: vec![CoMetalEntry {
                    metal: "Ag".to_string(),
                    metal_qty: ExactQuantity::new(
                        ExactRatio::from_i64(40_023_000),
                        MetalUnit::TroyOz,
                    ),
                }],
            },
        ],
        cp_acts: vec!["CPA-PV-2025-RES".to_string()],
        mnpi: Confidentiality::public(),
        supersedes: None,
    }
}

/// Builds Pueblo Viejo's 2026 Mineral Resources statement (100% project basis; inclusive of reserves;
/// $2,000 Au / $25 Ag; 2 sig figs for tonnes/ounces, 2 dec M&I grades, 1 dec Inferred grades;
/// FACT E262, PV TR p.208).
fn pv_2026_resources_statement() -> EstimateStatement {
    EstimateStatement {
        statement_id: "PV-MR-2025-12-31".to_string(),
        deposit_id: "pueblo_viejo".to_string(),
        effective_date: DateYmd::new(2025, 12, 31).expect("date"),
        kind: StatementKind::Resource,
        snapshot: SnapshotTriple {
            evidence_cut: d32(b"pv-2025-mr-evidence-cut"),
            spec_hash: d32(b"pv-2025-mr-spec"),
            projection_receipt_hashes: vec![d32(b"pv-2025-mr-proj")],
        },
        process_inventory: ProcessInventoryInclusion::Excluded,
        price_deck_ref: "PV-MR-AU2000-AG25-2025".to_string(),
        cutoffs: vec![CutoffSpec {
            domain: "PV-DEPOSIT".to_string(),
            metal: "AuEq".to_string(),
            value: ExactRatio::new(100, 100).expect("cog"),
            unit: "g/t".to_string(),
            basis_note: "Resource pit shell at $2,000/oz Au, $25/oz Ag (PV TR p.208)".to_string(),
        }],
        ownership_share: ExactRatio::new(60, 100).expect("60% Barrick in PVD"),
        resource_inclusion: ResourceInclusion::Inclusive,
        qp_relationship: QpRelationship::Employee,
        item22: Item22Treatment::ProducingIssuerExemption,
        rows: vec![
            // Measured: 108.5 Mt -> "110", Au 7.220 Moz -> "7.2" (2.07 g/t), Ag 38.900 Moz -> "39" (11.15 g/t)
            StatementRow {
                row_id: "PV-MR-MEASURED".to_string(),
                domain: "PV-DEPOSIT".to_string(),
                source: SourceKind::InSituOpenPit,
                route: Some(ProcessRoute::FlotationPox),
                point_of_reference: PointOfReference::InSitu,
                metal_stage: MetalStage::Contained,
                tonnes: Some(DryTonnes::new(ExactRatio::from_i64(108_500_000)).expect("t")),
                class: ClassificationLabel::Resource(ResourceClass::Measured),
                metal: "Au".to_string(),
                metal_qty: ExactQuantity::new(ExactRatio::from_i64(7_220_000), MetalUnit::TroyOz),
                co_metals: vec![CoMetalEntry {
                    metal: "Ag".to_string(),
                    metal_qty: ExactQuantity::new(
                        ExactRatio::from_i64(38_900_000),
                        MetalUnit::TroyOz,
                    ),
                }],
            },
            // Indicated: 301.5 Mt -> "300", Au 17.640 Moz -> "18" (1.82 g/t), Ag 108.180 Moz -> "110" (11.16 g/t)
            StatementRow {
                row_id: "PV-MR-INDICATED".to_string(),
                domain: "PV-DEPOSIT".to_string(),
                source: SourceKind::InSituOpenPit,
                route: Some(ProcessRoute::FlotationPox),
                point_of_reference: PointOfReference::InSitu,
                metal_stage: MetalStage::Contained,
                tonnes: Some(DryTonnes::new(ExactRatio::from_i64(301_500_000)).expect("t")),
                class: ClassificationLabel::Resource(ResourceClass::Indicated),
                metal: "Au".to_string(),
                metal_qty: ExactQuantity::new(ExactRatio::from_i64(17_640_000), MetalUnit::TroyOz),
                co_metals: vec![CoMetalEntry {
                    metal: "Ag".to_string(),
                    metal_qty: ExactQuantity::new(
                        ExactRatio::from_i64(108_180_000),
                        MetalUnit::TroyOz,
                    ),
                }],
            },
            // Inferred: 15.9 Mt -> "16", Au 0.770 Moz -> "0.77" (1.5 g/t, 1 dec!), Ag 4.240 Moz -> "4.2" (8.3 g/t, 1 dec!)
            StatementRow {
                row_id: "PV-MR-INFERRED".to_string(),
                domain: "PV-DEPOSIT".to_string(),
                source: SourceKind::InSituOpenPit,
                route: Some(ProcessRoute::FlotationPox),
                point_of_reference: PointOfReference::InSitu,
                metal_stage: MetalStage::Contained,
                tonnes: Some(DryTonnes::new(ExactRatio::from_i64(15_900_000)).expect("t")),
                class: ClassificationLabel::Resource(ResourceClass::Inferred),
                metal: "Au".to_string(),
                metal_qty: ExactQuantity::new(ExactRatio::from_i64(770_000), MetalUnit::TroyOz),
                co_metals: vec![CoMetalEntry {
                    metal: "Ag".to_string(),
                    metal_qty: ExactQuantity::new(
                        ExactRatio::from_i64(4_240_000),
                        MetalUnit::TroyOz,
                    ),
                }],
            },
        ],
        cp_acts: vec!["CPA-PV-2025-MR".to_string()],
        mnpi: Confidentiality::public(),
        supersedes: None,
    }
}

/// BD-293 Parity test: matches BOTH published Pueblo Viejo 2026 Mineral Reserves (p.213) and
/// Mineral Resources (p.208) two-significant-digit tables cell-for-cell from unrounded internal rows,
/// proving unrounded-first summation, zero double-counting of co-metal tonnes, and PO-HALL-1 purity.
#[test]
fn test_bd293_pueblo_viejo_2026_reserves_and_resources_two_sig_digit_render() {
    const { assert!(!RESERVE_DISCLOSURE_CLAIM) };

    let res_stmt = pv_2026_reserves_statement();
    // Canonical ESTM round-trip with co_metals and cutoffs!
    let encoded = res_stmt.canonical_bytes().expect("encode pv res");
    assert_eq!(
        EstimateStatement::decode_canonical(&encoded).expect("decode pv res"),
        res_stmt
    );
    // Dry tonnes are NOT double-counted across Au + Ag!
    assert_eq!(
        res_stmt.total_tonnes().expect("tonnes"),
        DryTonnes::new(ExactRatio::from_i64(309_700_000)).expect("t")
    );

    let mut res_acts = BTreeMap::new();
    let act = pv_reserve_cp_act();
    res_acts.insert(act.act_id.clone(), act);

    let spec = TableRenderSpec {
        code: DisclosureCode::Ni43101Current,
        lane: RenderLane::Public,
        ownership_basis: OwnershipBasis::Project100,
        contains_internal_sensitivity: false,
        metals: vec![
            ("Au".to_string(), MetalUnit::TroyOz),
            ("Ag".to_string(), MetalUnit::TroyOz),
        ],
        rounding: TableRoundingRule::pueblo_viejo_2026(),
    };

    let tbl = render_statement_table(&res_stmt, &res_acts, &spec).expect("render pv reserves");
    assert!(!tbl.reserve_disclosure_claim());
    assert_eq!(tbl.draft_banner, None);
    assert_eq!(tbl.process_inventory, ProcessInventoryInclusion::Excluded);
    assert_eq!(tbl.resource_inclusion, ResourceInclusion::Inclusive);
    assert_eq!(tbl.qp_relationship, QpRelationship::Employee);
    assert_eq!(tbl.item22, Item22Treatment::ProducingIssuerExemption);

    // Row 0: Open pit Proven -> 89 Mt | 2.22 g/t Au | 6.4 Moz Au (ROM at crusher, FlotationPox, Contained)
    assert_eq!(
        tbl.rows[0].point_of_reference,
        PointOfReference::RomAtCrusher
    );
    assert_eq!(tbl.rows[0].route, Some(ProcessRoute::FlotationPox));
    assert_eq!(tbl.rows[0].metal_stage, MetalStage::Contained);
    assert_eq!(tbl.rows[0].rounded_tonnes, "89");
    assert_eq!(tbl.rows[0].metals[0].rounded_grade_gpt, "2.22");
    assert_eq!(tbl.rows[0].metals[0].rounded_amount, "6.4");

    // Row 1: Open pit Probable -> 130 Mt | 1.95 g/t Au | 8.1 Moz Au | 11.58 g/t Ag | 48 Moz Ag
    assert_eq!(tbl.rows[1].rounded_tonnes, "130");
    assert_eq!(tbl.rows[1].metals[0].rounded_grade_gpt, "1.95");
    assert_eq!(tbl.rows[1].metals[0].rounded_amount, "8.1");
    assert_eq!(tbl.rows[1].metals[1].rounded_grade_gpt, "11.58");
    assert_eq!(tbl.rows[1].metals[1].rounded_amount, "48");

    // Row 2: Stockpiles Probable -> 92 Mt | 2.04 g/t Au | 6.0 Moz Au | 13.59 g/t Ag | 40 Moz Ag
    assert_eq!(tbl.rows[2].source, SourceKind::Stockpile);
    assert_eq!(tbl.rows[2].rounded_tonnes, "92");
    assert_eq!(tbl.rows[2].metals[0].rounded_grade_gpt, "2.04");
    assert_eq!(tbl.rows[2].metals[0].rounded_amount, "6.0");
    assert_eq!(tbl.rows[2].metals[1].rounded_grade_gpt, "13.59");
    assert_eq!(tbl.rows[2].metals[1].rounded_amount, "40");

    // Primary Total P&P (summed UNROUNDED first: 309.7 Mt -> "310", 20.481 Moz -> "20" — whereas summing
    // rounded 6.4 + 8.1 + 6.0 = 20.5 would falsely round to 21!):
    assert_eq!(tbl.primary_total.label, "Total P&P");
    assert_eq!(tbl.primary_total.rounded_tonnes, "310");
    assert_eq!(tbl.primary_total.metals[0].rounded_grade_gpt, "2.06");
    assert_eq!(tbl.primary_total.metals[0].rounded_amount, "20");
    assert_eq!(tbl.primary_total.metals[1].rounded_grade_gpt, "12.30");
    assert_eq!(tbl.primary_total.metals[1].rounded_amount, "120");

    // PO-HALL-1: pure-function bitwise determinism across repeated renders.
    let tbl_repeat = render_statement_table(&res_stmt, &res_acts, &spec).expect("repeat");
    assert_eq!(tbl, tbl_repeat);
    assert_eq!(tbl.digest, tbl_repeat.digest);

    // Barrick 60% attributable render scales tonnes & metal by exact 3/5 while preserving grades identically!
    let mut attr_spec = spec.clone();
    attr_spec.ownership_basis = OwnershipBasis::Attributable;
    let tbl_60 = render_statement_table(&res_stmt, &res_acts, &attr_spec).expect("render 60%");
    assert_ne!(tbl_60.digest, tbl.digest);
    // 309.7 Mt * 0.60 = 185.82 Mt -> "190"; 20.481 Moz * 0.60 = 12.2886 Moz -> "12"; grade stays "2.06"!
    assert_eq!(tbl_60.primary_total.rounded_tonnes, "190");
    assert_eq!(tbl_60.primary_total.metals[0].rounded_amount, "12");
    assert_eq!(tbl_60.primary_total.metals[0].rounded_grade_gpt, "2.06");
    assert_eq!(tbl_60.primary_total.metals[1].rounded_grade_gpt, "12.30");

    // --- Pueblo Viejo 2026 Mineral Resources (p.208, inclusive of reserves, E262) ---
    let mr_stmt = pv_2026_resources_statement();
    let mut mr_acts = BTreeMap::new();
    let mr_act = pv_resource_cp_act();
    mr_acts.insert(mr_act.act_id.clone(), mr_act);

    let mr_tbl = render_statement_table(&mr_stmt, &mr_acts, &spec).expect("render pv resources");
    // Measured: 110 Mt | 2.07 g/t Au | 7.2 Moz Au | 11.15 g/t Ag | 39 Moz Ag
    assert_eq!(mr_tbl.rows[0].rounded_tonnes, "110");
    assert_eq!(mr_tbl.rows[0].metals[0].rounded_grade_gpt, "2.07");
    assert_eq!(mr_tbl.rows[0].metals[0].rounded_amount, "7.2");
    assert_eq!(mr_tbl.rows[0].metals[1].rounded_grade_gpt, "11.15");
    assert_eq!(mr_tbl.rows[0].metals[1].rounded_amount, "39");

    // Indicated: 300 Mt | 1.82 g/t Au | 18 Moz Au | 11.16 g/t Ag | 110 Moz Ag
    assert_eq!(mr_tbl.rows[1].rounded_tonnes, "300");
    assert_eq!(mr_tbl.rows[1].metals[0].rounded_grade_gpt, "1.82");
    assert_eq!(mr_tbl.rows[1].metals[0].rounded_amount, "18");
    assert_eq!(mr_tbl.rows[1].metals[1].rounded_grade_gpt, "11.16");
    assert_eq!(mr_tbl.rows[1].metals[1].rounded_amount, "110");

    // Inferred: 16 Mt | 1.5 g/t Au (1 dec!) | 0.77 Moz Au | 8.3 g/t Ag (1 dec!) | 4.2 Moz Ag
    assert_eq!(mr_tbl.rows[2].rounded_tonnes, "16");
    assert_eq!(mr_tbl.rows[2].metals[0].rounded_grade_gpt, "1.5");
    assert_eq!(mr_tbl.rows[2].metals[0].rounded_amount, "0.77");
    assert_eq!(mr_tbl.rows[2].metals[1].rounded_grade_gpt, "8.3");
    assert_eq!(mr_tbl.rows[2].metals[1].rounded_amount, "4.2");

    // Primary Total M&I (EXCLUDES Inferred per CRIRSCO/NI 43-101):
    // 410 Mt | 1.89 g/t Au | 25 Moz Au | 11.16 g/t Ag | 150 Moz Ag
    assert_eq!(mr_tbl.primary_total.label, "Total M&I");
    assert_eq!(mr_tbl.primary_total.rounded_tonnes, "410");
    assert_eq!(mr_tbl.primary_total.metals[0].rounded_grade_gpt, "1.89");
    assert_eq!(mr_tbl.primary_total.metals[0].rounded_amount, "25");
    assert_eq!(mr_tbl.primary_total.metals[1].rounded_grade_gpt, "11.16");
    assert_eq!(mr_tbl.primary_total.metals[1].rounded_amount, "150");
}

/// Guards G-HALL-2, G-HALL-3, G-HALL-4, G-HALL-5 and PO-HALL-1 digest sensitivity to rounding/code.
#[test]
fn test_bd293_renderer_guards_g_hall_2_3_4_5_and_po_hall_1_sensitivity() {
    let mut stmt = pv_2026_reserves_statement();
    let mut acts = BTreeMap::new();
    let act = pv_reserve_cp_act();
    acts.insert(act.act_id.clone(), act);

    let base_spec = TableRenderSpec {
        code: DisclosureCode::Sk1300,
        lane: RenderLane::Public,
        ownership_basis: OwnershipBasis::Project100,
        contains_internal_sensitivity: false,
        metals: vec![("Au".to_string(), MetalUnit::TroyOz)],
        rounding: TableRoundingRule::pueblo_viejo_2026(),
    };

    // 1. G-HALL-2: JORC 2026 Draft and NI 43-101 Proposed carry DRAFT_STANDARD_BANNER.
    let mut draft_spec = base_spec.clone();
    draft_spec.code = DisclosureCode::Jorc2026Draft;
    let draft_tbl = render_statement_table(&stmt, &acts, &draft_spec).expect("jorc draft");
    assert_eq!(
        draft_tbl.draft_banner.as_deref(),
        Some(DRAFT_STANDARD_BANNER)
    );

    let mut prop_spec = base_spec.clone();
    prop_spec.code = DisclosureCode::Ni43101Proposed;
    let prop_tbl = render_statement_table(&stmt, &acts, &prop_spec).expect("ni43101 proposed");
    assert_eq!(
        prop_tbl.draft_banner.as_deref(),
        Some(DRAFT_STANDARD_BANNER)
    );
    assert_ne!(draft_tbl.digest, prop_tbl.digest);

    // 2. G-HALL-4: S-K 1300 succeeds when cutoffs present, refuses when cutoffs empty!
    let sk_ok = render_statement_table(&stmt, &acts, &base_spec).expect("sk1300 with cutoff");
    assert_eq!(sk_ok.draft_banner, None);
    let saved_cutoffs = std::mem::take(&mut stmt.cutoffs);
    assert_eq!(
        render_statement_table(&stmt, &acts, &base_spec)
            .expect_err("G-HALL-4 refuses S-K 1300 without cutoff")
            .to_refusal()
            .code,
        "FMINE-REF-109"
    );
    stmt.cutoffs = saved_cutoffs;

    // 3. G-HALL-3: missing CP act refused with FMINE-REF-304.
    let empty_acts = BTreeMap::new();
    assert_eq!(
        render_statement_table(&stmt, &empty_acts, &base_spec)
            .expect_err("G-HALL-3 refuses missing CP act")
            .to_refusal()
            .code,
        "FMINE-REF-304"
    );

    // 4. G-HALL-5: internal sensitivity or MNPI statement refused on RenderLane::Public (FMINE-REF-301, exit 7),
    //    but permitted on RenderLane::Internal.
    let mut sens_pub = base_spec.clone();
    sens_pub.contains_internal_sensitivity = true;
    let err_sens = render_statement_table(&stmt, &acts, &sens_pub).expect_err("G-HALL-5 sens");
    assert_eq!(
        (err_sens.to_refusal().code, err_sens.to_refusal().exit_code),
        ("FMINE-REF-301", 7)
    );

    let reg = LabelRegistry::new(["pv_jv"], ["W-PV-26"]).expect("reg");
    let wall = reg.wall("W-PV-26").expect("wall");
    stmt.mnpi = Confidentiality::mnpi(wall);
    let err_mnpi = render_statement_table(&stmt, &acts, &base_spec).expect_err("G-HALL-5 mnpi");
    assert_eq!(
        (err_mnpi.to_refusal().code, err_mnpi.to_refusal().exit_code),
        ("FMINE-REF-301", 7)
    );

    let mut internal_spec = sens_pub;
    internal_spec.lane = RenderLane::Internal;
    let internal_tbl = render_statement_table(&stmt, &acts, &internal_spec).expect("internal ok");
    assert_eq!(internal_tbl.lane, RenderLane::Internal);

    // 5. PO-HALL-1: changing rounding rule deterministically changes digest even when formatted strings match.
    let mut even_spec = internal_spec.clone();
    even_spec.rounding.tonnes_rounding = NumberRounding::SignificantDigits {
        sig_figs: 2,
        mode: RoundingMode::HalfToEven,
    };
    let even_tbl = render_statement_table(&stmt, &acts, &even_spec).expect("even");
    assert_ne!(even_tbl.digest, internal_tbl.digest);
}
