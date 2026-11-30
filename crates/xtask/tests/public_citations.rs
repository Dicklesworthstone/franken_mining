//! BD-329.S2 slice: source-to-report citation integrity with explicit mutation controls.
//! Invented workbook answers establish implementation behavior, not an issuer-data gate.

#![allow(clippy::expect_used)]

use fmine_core::hash::Digest32;
use fmine_io::xlsx::MinimalCell;
use fmine_public::aisc::{Calc, IdentityState, OperandRole, OperandValue};
use fmine_public::citation::{report_findings, validate_report};
use fmine_public::key::{self, PublicValue};
use fmine_public::mine_ledger::{CostLayerUnavailable, CostLayerValue, Family, State};
use fmine_public::{PublicAssuranceReport, run_synthetic_assurance};
use fmine_units::ExactQty as Rat;

fn fixture() -> PublicAssuranceReport {
    run_synthetic_assurance(&[]).expect("invented source-to-report run")
}

fn has(report: &PublicAssuranceReport, path: &str, kind: &str) {
    let findings = report_findings(report);
    assert!(
        findings.iter().any(|f| f.path == path && f.kind == kind),
        "missing {path}: {kind}; found {findings:?}"
    );
    let refusal = validate_report(report).expect_err("inconsistent citations must refuse");
    assert_eq!((refusal.code, refusal.exit_code), ("FMINE-REF-208", 3));
    assert!(refusal.what.contains(path));
}

fn numeric_cell(report: &PublicAssuranceReport) -> (usize, String) {
    report
        .public_claims
        .cells
        .iter()
        .enumerate()
        .find(|(_, (_, cell))| matches!(cell.claim.value, PublicValue::Number { .. }))
        .map(|(index, (at, _))| (index, at.clone()))
        .expect("the fixture contains a numeric Claim")
}

#[test]
fn valid_source_claims_and_existing_refusals_are_preserved() {
    let report = fixture();
    assert!(!report.public_claims.cells.is_empty());
    assert!(
        report
            .instances
            .iter()
            .any(|i| matches!(i.calc, Calc::None))
    );
    assert!(report.instances.iter().any(|i| i.state.code() == "v"));
    assert!(
        report
            .public_claims
            .cells
            .values()
            .any(|c| matches!(c.claim.value, PublicValue::Nil { .. }))
    );
    assert!(report_findings(&report).is_empty());
    validate_report(&report).expect("valid citations");
    assert_eq!(report.to_json(), fixture().to_json());
}

#[test]
fn raw_and_displayed_numeric_mutations_name_the_exact_payload_path() {
    for displayed_only in [false, true] {
        let mut report = fixture();
        let (index, at) = numeric_cell(&report);
        let cell = report
            .public_claims
            .cells
            .get_mut(&at)
            .expect("numeric cell");
        if let PublicValue::Number {
            stored, displayed, ..
        } = &mut cell.claim.value
        {
            if displayed_only {
                *displayed = Ok("999999".into());
            } else {
                *stored = "999999".into();
            }
        }
        has(
            &report,
            &format!("$.public_claims.cells[{index}].value"),
            "source_value_mismatch",
        );
    }
}

#[test]
fn missing_digest_anchor_and_rebound_vintage_refuse() {
    for case in 0..3 {
        let mut report = fixture();
        let (index, at) = numeric_cell(&report);
        let cell = report
            .public_claims
            .cells
            .get_mut(&at)
            .expect("numeric cell");
        let (field, kind) = match case {
            0 => {
                cell.key.reporting_vintage.file_sha256.clear();
                ("sha256", "source_digest_mismatch")
            }
            1 => {
                cell.claim.anchors.clear();
                ("claim_id", "source_anchor_mismatch")
            }
            _ => {
                cell.key.reporting_vintage.release = "2099Q4".into();
                ("vintage", "source_identity_mismatch")
            }
        };
        has(
            &report,
            &format!("$.public_claims.cells[{index}].{field}"),
            kind,
        );
    }
}

#[test]
fn a_semantic_key_cannot_reuse_another_claims_content_address() {
    let mut report = fixture();
    let (index, at) = numeric_cell(&report);
    report
        .public_claims
        .cells
        .get_mut(&at)
        .expect("cell")
        .key
        .subject = "Another site".into();
    has(
        &report,
        &format!("$.public_claims.cells[{index}].claim_id"),
        "claim_value_tag_mismatch",
    );
}

#[test]
fn missing_unregistered_and_duplicate_source_locators_refuse() {
    let mut report = fixture();
    let (index, at) = numeric_cell(&report);
    report
        .public_claims
        .cells
        .get_mut(&at)
        .expect("cell")
        .locator = "unregistered.xlsx:S!A1".into();
    has(
        &report,
        &format!("$.public_claims.cells[{index}].at"),
        "unregistered_source",
    );

    let mut report = fixture();
    let source = report.sources[0].clone();
    let index = report.sources.len();
    report.sources.push(source);
    has(
        &report,
        &format!("$.sources[{index}].file"),
        "duplicate_source",
    );

    let mut report = fixture();
    report.sources.clear();
    assert!(
        report_findings(&report)
            .iter()
            .any(|f| f.kind == "unregistered_source")
    );
    assert!(validate_report(&report).is_err());
}

#[test]
fn cached_aisc_operands_cannot_differ_from_the_loaded_cell() {
    let mut report = fixture();
    let (index, operand_index) = report
        .instances
        .iter()
        .enumerate()
        .find_map(|(i, instance)| {
            instance
                .operands
                .iter()
                .position(|o| matches!(o.value, OperandValue::Int(_)))
                .map(|j| (i, j))
        })
        .expect("numeric arithmetic operand");
    if let OperandValue::Int(value) = &mut report.instances[index].operands[operand_index].value {
        *value += 1;
    }
    has(
        &report,
        &format!("$.instances[{index}].cited.operands[{operand_index}]"),
        "source_value_mismatch",
    );
}

#[test]
fn cached_sums_and_numeric_line_counts_need_their_original_ancestry() {
    for rate_case in [false, true] {
        let mut report = fixture();
        let index = report
            .instances
            .iter()
            .position(|i| {
                if rate_case {
                    matches!(i.calc, Calc::Rate(_))
                } else {
                    matches!(i.calc, Calc::Footing { .. })
                }
            })
            .expect("the fixture contains both calculations");
        match &mut report.instances[index].calc {
            Calc::Footing { component_sum, .. } => *component_sum += 1,
            Calc::Rate(rate) => rate.k += 1,
            Calc::None => panic!("selected arithmetic calculation"),
        }
        has(
            &report,
            &format!("$.instances[{index}].cited.derived"),
            "derived_input_mismatch",
        );
    }
    let mut report = fixture();
    let index = report
        .instances
        .iter()
        .position(|i| matches!(i.calc, Calc::Footing { .. }))
        .expect("footing");
    report.instances[index]
        .operands
        .retain(|o| o.role != OperandRole::Line);
    has(
        &report,
        &format!("$.instances[{index}].cited.derived"),
        "derived_input_mismatch",
    );
}

#[test]
fn hidden_exception_operands_must_match_the_loaded_sheet() {
    let mut report = fixture();
    let exception = report
        .hidden_scope
        .instances
        .iter_mut()
        .find(|instance| matches!(instance.state, IdentityState::IssuerDiscrepancy(_)))
        .expect("synthetic hidden footing discrepancy");
    let (index, total) = exception
        .operands
        .iter_mut()
        .enumerate()
        .find(|(_, operand)| operand.role == OperandRole::Total)
        .expect("hidden footing total");
    let OperandValue::Int(value) = &mut total.value else {
        panic!("hidden total must be numeric");
    };
    *value += 1;
    has(
        &report,
        &format!("$.hidden_scope.exceptions[0].cited.operands[{index}]"),
        "source_value_mismatch",
    );
}

#[test]
fn rendered_footing_certificate_must_match_its_calculation_and_operands() {
    let report = fixture();
    for hidden in [false, true] {
        for field in [
            "printed",
            "component_sum",
            "residual",
            "total_cell",
            "line_cells",
            "sign_flip_witness",
        ] {
            let mut changed = report.clone();
            let (section, instances) = if hidden {
                ("hidden_scope", &mut changed.hidden_scope.instances)
            } else {
                ("identity_ledger", &mut changed.instances)
            };
            let (index, certificate) = instances
                .iter_mut()
                .filter(|i| matches!(i.state.code(), "ii" | "iii" | "iv"))
                .enumerate()
                .find_map(|(index, i)| match &mut i.state {
                    IdentityState::IssuerDiscrepancy(certificate) => Some((index, certificate)),
                    _ => None,
                })
                .expect("synthetic footing discrepancy");
            match field {
                "printed" => certificate.printed += 1,
                "component_sum" => certificate.component_sum += 1,
                "residual" => certificate.residual += 1,
                "total_cell" => certificate.total_cell = "A1".into(),
                "line_cells" => certificate.line_cells.clear(),
                _ => certificate.sign_flip_witness = Some("A1".into()),
            }
            has(
                &changed,
                &format!("$.{section}.exceptions[{index}].certificate.{field}"),
                "footing_certificate_mismatch",
            );
        }
    }
}

#[test]
fn missing_source_cells_are_retained_as_missing_without_fabricating_a_number() {
    let mut report = fixture();
    let (_, at) = numeric_cell(&report);
    let mut key = report.public_claims.cells[&at].key.clone();
    let file = at.split_once(':').expect("source locator").0;
    let source = report
        .sources
        .iter()
        .find(|s| s.file_name == file)
        .expect("source");
    let sheet = &source.workbook.sheets[0];
    assert!(sheet.cell(999, 26).is_none());
    key.line.label = "declared missing observation".into();
    let missing = key::public_claim(
        &source.workbook,
        &sheet.name,
        "Z999",
        key,
        PublicValue::Missing,
    );
    report
        .public_claims
        .cells
        .insert(missing.locator.clone(), missing);
    validate_report(&report).expect("a supported missing value remains a missing value");
}

#[test]
fn copied_mine_stats_claims_and_their_digest_are_checked() {
    let text = |s: &str| MinimalCell::Text(s.into());
    let bytes = fmine_io::xlsx::build_minimal_xlsx(&[fmine_io::xlsx::MinimalSheet {
        name: "Minestats1".into(),
        hidden: false,
        cells: vec![
            ("A1".into(), text("Mine Statistics (Gold)")),
            ("B2".into(), text("Site A (61.5%)1")),
            ("A3".into(), text("For the three months ended March 31,")),
            ("B3".into(), MinimalCell::Number(2030.0)),
            ("A4".into(), text("Recovery rate (percent)")),
            ("B4".into(), MinimalCell::Number(88.5)),
        ],
    }]);
    let workbook = fmine_io::xlsx::Workbook::from_bytes("Synthetic_Mine_Stats.xlsx", &bytes)
        .expect("workbook");
    let source = fmine_public::LoadedSource {
        file_name: "Synthetic_Mine_Stats.xlsx".into(),
        kind: fmine_public::sources::SourceKind::MineStats,
        quarter: "2030Q1".into(),
        url: "https://example.invalid/Synthetic_Mine_Stats.xlsx".into(),
        url_basis: "synthetic".into(),
        bytes: bytes.len() as u64,
        census: workbook.cell_census(),
        workbook,
    };
    let mut profile = fmine_public::synthetic::synthetic_profile();
    profile.subjects = vec!["Site A".into()];
    profile.reconstructions.clear();
    profile.shares.clear();
    profile.regions.clear();
    let base = fmine_public::assess(&profile, fmine_public::Lane::Synthetic, vec![source]);
    validate_report(&base).expect("valid synthetic Mine Stats report");
    assert!(!base.mine_stats_claims.claims.is_empty());

    let mut report = base.clone();
    report.mine_stats_claims.claims[0].key.subject = "Unbound copy".into();
    has(
        &report,
        "$.mine_stats_claims.claims[0]",
        "noncanonical_mine_stats_claim",
    );
    let mut report = base;
    report.mine_stats_claims.digest = Digest32([0; 32]);
    has(
        &report,
        "$.mine_stats_claims.digest",
        "projection_digest_mismatch",
    );
}

#[test]
fn additional_interpretation_anchors_survive_the_primary_source_check() {
    let mut report = fixture();
    let (_, at) = numeric_cell(&report);
    let original = report.public_claims.cells[&at].clone();
    let primary = original.claim.anchors[0].clone();
    let mut interpretation = primary.clone();
    interpretation.locator = "Q1 2030!A1".into();
    let rebuilt = key::public_claim_anchored(
        primary,
        vec![interpretation],
        original.key.clone(),
        original.claim.value.clone(),
    );
    report.public_claims.cells.get_mut(&at).expect("cell").claim = rebuilt.claim;
    let replacement = report.public_claims.cells[&at].clone();
    for cell in &mut report.mine_stats_claims.claims {
        if cell.locator == at {
            *cell = replacement.clone();
        }
    }
    report.mine_stats_claims.digest = key::claims_digest(&report.mine_stats_claims.claims);
    validate_report(&report).expect("additional interpretation provenance remains intact");
}

#[test]
fn every_loader_placeholder_token_preserves_the_existing_arithmetic() {
    let denominator = fixture().instances.len();
    for token in ["-", "–", "—", "n/a", "N/A", "NA", "na", " NA "] {
        let report = run_synthetic_assurance(&[("B7".into(), MinimalCell::Text(token.into()))])
            .expect("a loader-recognized placeholder is an exact zero line");
        assert_eq!(report.instances.len(), denominator);
        assert!(report.instances.iter().any(|instance| {
            instance.subject == "Site A" && matches!(instance.calc, Calc::Footing { .. })
        }));
        assert!(
            report
                .instances
                .iter()
                .flat_map(|i| &i.operands)
                .any(|operand| {
                    operand.file == "Synthetic_AISC.xlsx"
                        && operand.sheet == "Q1 2030"
                        && operand.cell == "B7"
                        && matches!(&operand.value, OperandValue::Token(stored) if stored == token)
                })
        );
        validate_report(&report).expect("placeholder semantics agree with the loader");
    }
}

/// Invented source bytes with a computable company residual and an ownership discrepancy.
/// The unused site's inconsistent share also supplies an exact correction witness to mutate.
fn mine_projection_fixture(blank_region_sales: bool) -> PublicAssuranceReport {
    use fmine_io::xlsx::{MinimalSheet, Workbook, build_minimal_xlsx};
    use fmine_public::sources::{RegionMemberRow, SourceKind};
    let text = |s: &str| MinimalCell::Text(s.into());
    let mut cells = vec![
        ("A3".into(), text("For the three months ended March 31,")),
        ("B3".into(), MinimalCell::Number(2030.0)),
    ];
    let columns = ["B", "C", "D", "E", "F", "G"];
    for (column, label) in columns.iter().zip([
        "Gold produced (000s oz 100%)",
        "Gold produced (000s oz attributable)",
        "Gold sold (000s oz attributable)",
        "Cost of sales ($/oz)",
        "Total cash costs ($/oz)",
        "All-in sustaining costs ($/oz)",
    ]) {
        cells.push((format!("{column}4"), text(label)));
    }
    for (index, (subject, values)) in [
        ("Region North", [100, 100, 100, 1000, 1000, 1000]),
        ("Region South", [300, 300, 300, 2000, 2000, 2000]),
        ("Total Gold", [400, 400, 400, 1800, 1750, 1700]),
        ("Site A (100%)", [100, 100, 100, 1000, 1000, 1000]),
        ("Site B (100%)", [300, 300, 300, 2000, 2000, 2000]),
        ("Site C (50%)", [100, 80, 80, 900, 900, 900]),
    ]
    .into_iter()
    .enumerate()
    {
        let row = index + 5;
        cells.push((format!("A{row}"), text(subject)));
        for (column, value) in columns.iter().zip(values) {
            if !(blank_region_sales && row == 5 && *column == "D") {
                cells.push((format!("{column}{row}"), MinimalCell::Number(value.into())));
            }
        }
    }
    let file = "citation_mine_stats.xlsx";
    let bytes = build_minimal_xlsx(&[MinimalSheet {
        name: "QTD".into(),
        hidden: false,
        cells,
    }]);
    let workbook = Workbook::from_bytes(file, &bytes).expect("invented Mine Stats source");
    let source = fmine_public::LoadedSource {
        file_name: file.into(),
        kind: SourceKind::MineStats,
        quarter: "2030Q1".into(),
        url: "https://example.invalid/citation_mine_stats.xlsx".into(),
        url_basis: "synthetic".into(),
        bytes: bytes.len() as u64,
        census: workbook.cell_census(),
        workbook,
    };
    let mut profile = fmine_public::synthetic::synthetic_profile();
    profile.subjects = ["Site A", "Site B", "Site C"].map(str::to_owned).into();
    profile.regions = ["Region North", "Region South"].map(str::to_owned).into();
    profile.shares.clear();
    profile.reconstructions.clear();
    profile.missing_facts.clear();
    profile.region_members = [("Region North", "Site A"), ("Region South", "Site B")]
        .into_iter()
        .map(|(region, member)| RegionMemberRow {
            region: region.into(),
            member: member.into(),
            first: "2030Q1".into(),
            last: None,
        })
        .collect();
    fmine_public::assess(&profile, fmine_public::Lane::Synthetic, vec![source])
}

#[test]
fn assessed_mine_stats_projections_preserve_their_source_derived_results() {
    let report = mine_projection_fixture(false);
    validate_report(&report).expect("unchanged assessment projections");
    assert_eq!(report.mine_ledger.cost_layers.rows.len(), 3);
    assert!(
        report
            .mine_ledger
            .instances
            .iter()
            .any(|i| i.state == State::Discrepancy)
    );
    assert!(!report.mine_ledger.infeasible.is_empty());
    let cost = report
        .mine_ledger
        .cost_layers
        .rows
        .iter()
        .find(|row| row.field == "cos_usd_per_oz")
        .expect("cost of sales residual");
    let amounts = cost.result.as_ref().expect("source-derived residual");
    assert_eq!(amounts.weighted_point, Rat::from_integer(1750));
    assert_eq!(amounts.point, Rat::from_integer(50));
    assert_eq!(
        amounts.interval,
        (Rat::new(191, 4).unwrap(), Rat::new(209, 4).unwrap())
    );
    let cloned = report.clone();
    validate_report(&cloned).expect("cloning retains assessment bindings");
    assert_eq!(report.to_json(), cloned.to_json());
    assert_eq!(report.to_json(), mine_projection_fixture(false).to_json());
}

#[test]
fn mine_stats_states_counts_and_corrections_cannot_change_after_assessment() {
    let base = mine_projection_fixture(false);
    for mutation in 0..8 {
        let mut report = base.clone();
        let ledger = &mut report.mine_ledger;
        match mutation {
            0 => ledger.components += 1,
            1 => {
                ledger
                    .instances
                    .iter_mut()
                    .find(|i| i.state == State::Discrepancy)
                    .expect("ownership discrepancy")
                    .state = State::Consistent;
            }
            2 => ledger.instances[0].cells[0] = Some("2030Q1:QTD!G7".into()),
            3 => ledger.instances[0].share = Some(Rat::new(7, 10).unwrap()),
            4 => {
                ledger.instances.pop();
            }
            5 => ledger.infeasible[0].instances.clear(),
            6 => ledger.infeasible[0].cells.clear(),
            _ => {
                let (_, range) = ledger
                    .infeasible
                    .iter_mut()
                    .flat_map(|c| &mut c.corrections)
                    .flat_map(|c| &mut c.implied)
                    .next()
                    .expect("exact correction range");
                *range = Err("invented range refusal".into());
            }
        }
        has(
            &report,
            "$.mine_stats_ledger",
            "assessment_projection_mismatch",
        );
    }
}

#[test]
fn company_cost_values_bounds_and_population_cannot_change_after_assessment() {
    let base = mine_projection_fixture(false);
    for mutation in 0..6 {
        let mut report = base.clone();
        let rows = &mut report.mine_ledger.cost_layers.rows;
        match mutation {
            0..=2 => {
                let amounts = rows[0].result.as_mut().expect("numeric company residual");
                let value = match mutation {
                    0 => &mut amounts.point,
                    1 => &mut amounts.interval.1,
                    _ => &mut amounts.weighted_point,
                };
                *value = value.checked_add(Rat::from_integer(1)).unwrap();
            }
            3 => {
                rows[0].result = Err(CostLayerUnavailable {
                    reason: "invented missing input",
                    at: None,
                });
            }
            4 => rows.clear(),
            _ => rows.push(rows[0].clone()),
        }
        has(
            &report,
            "$.company_cost_layers",
            "assessment_projection_mismatch",
        );
    }
}

#[test]
fn company_cost_sources_membership_and_operands_cannot_be_relabelled_after_assessment() {
    let base = mine_projection_fixture(false);
    for mutation in 0..6 {
        let mut report = base.clone();
        let row = &mut report.mine_ledger.cost_layers.rows[0];
        match mutation {
            0 => row.company.at = Some("2030Q1:QTD!G7".into()),
            1 => row.sources[0].1 = Digest32([0; 32]),
            2 => row.region_map[0].member = "Other site".into(),
            3 => row.regions[0].mapped = false,
            4 => {
                row.regions.pop();
            }
            _ => {
                let CostLayerValue::Number { step, .. } = &mut row.regions[0].rate.value else {
                    panic!("numeric source rate");
                };
                *step = Rat::from_integer(10);
            }
        }
        has(
            &report,
            "$.company_cost_layers",
            "assessment_projection_mismatch",
        );
    }
}

#[test]
fn unavailable_company_cost_results_remain_unavailable_without_new_source_evidence() {
    let mut report = mine_projection_fixture(true);
    validate_report(&report).expect("source-backed missing sales remain unavailable");
    assert!(
        report
            .mine_ledger
            .cost_layers
            .rows
            .iter()
            .all(|row| row.result.is_err())
    );
    report.mine_ledger.cost_layers.rows[0].result = mine_projection_fixture(false)
        .mine_ledger
        .cost_layers
        .rows[0]
        .result
        .clone();
    has(
        &report,
        "$.company_cost_layers",
        "assessment_projection_mismatch",
    );
}

#[test]
fn mine_stats_consistency_counts_and_histories_cannot_change_after_assessment() {
    let base = mine_projection_fixture(false);
    assert!(!base.mine_stats_consistency.histories.is_empty());
    for mutation in 0..4 {
        let mut report = base.clone();
        let consistency = &mut report.mine_stats_consistency;
        match mutation {
            0 => {
                *consistency
                    .identities
                    .all_files
                    .entry((Family::Ownership, "i"))
                    .or_default() += 1;
            }
            1 => consistency.identities.histories.clear(),
            2 => consistency.identities.histories[0].sequence[0].sha256 = "0".repeat(64),
            _ => {
                consistency
                    .subject_labels
                    .insert("Site A".into(), "Other site".into());
            }
        }
        has(
            &report,
            "$.mine_stats_consistency",
            "assessment_projection_mismatch",
        );
    }
}

#[test]
fn mine_stats_projection_bindings_reject_a_changed_source_context() {
    let base = mine_projection_fixture(false);
    for mutation in 0..4 {
        let mut report = base.clone();
        let source = &mut report.sources[0];
        match mutation {
            0 => source.file_name = "another.xlsx".into(),
            1 => source.quarter = "2030Q2".into(),
            2 => source.workbook.sha256[0] ^= 1,
            _ => source.kind = fmine_public::sources::SourceKind::AiscReconciliation,
        }
        has(
            &report,
            "$.mine_stats_ledger.sources",
            "assessment_source_mismatch",
        );
    }
}
