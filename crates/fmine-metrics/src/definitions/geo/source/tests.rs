//! Synthetic source records exercise the filing binder; no authentic issuer coverage is claimed.
//! Determinism: Exact

use super::*;

const BASIS: &str = "subject=example_mine;ownership=full;basis=reported production;population=declared company metals;currency=USD;metals=gold,copper,silver;reference_deck=budget;reference_version=2026-v1;reference_basis=budget prices;comparison_deck=realized;comparison_version=2026-H1;comparison_basis=realized prices;definition_page=2;definition_table=Definitions;definition_row=Production GEO;definition_col=Basis";

fn fixture() -> (DocumentRow, Vec<Accepted>) {
    let document = DocumentRow {
        file: "invented.pdf".into(),
        dir: "synthetic".into(),
        kind: "mda".into(),
        url: "https://example.invalid/invented.pdf".into(),
        url_basis: "synthetic fixture".into(),
        published_at: "2026-08-01".into(),
        published_at_basis: "FACT: invented test release".into(),
        pages: 3,
        bytes: 42,
        sha256: "12".repeat(32),
    };
    let rows = [
        ("gold_produced", "100.0", "oz"),
        ("copper_produced", "10000", "lb"),
        ("silver_produced", "1000", "oz"),
        ("reference_gold_price", "2000", "USD/oz"),
        ("reference_copper_price", "4.00", "USD/lb"),
        ("reference_silver_price", "20.0", "USD/oz"),
        ("comparison_gold_price", "2500", "USD/oz"),
        ("comparison_copper_price", "5.00", "USD/lb"),
        ("comparison_silver_price", "30.0", "USD/oz"),
    ]
    .into_iter()
    .map(|(role, token, unit)| Accepted {
        locator: Locator {
            doc: document.file.clone(),
            page: 1,
            table: "Production and prices".into(),
            row: role.into(),
            col: "H1".into(),
        },
        doc_sha256: document.sha256.clone(),
        token: token.into(),
        value: parse_token(token).unwrap(),
        quantity: format!("geo_test_{role}"),
        unit: unit.into(),
        basis: BASIS.into(),
        period: "2026H1".into(),
        readers: vec!["reader_a".into(), "reader_b".into()],
    })
    .collect();
    (document, rows)
}

fn run(document: &DocumentRow, rows: &[Accepted]) -> Result<Report, Refusal> {
    evaluate(
        "example_issuer",
        "geo_test",
        period("2026H1").unwrap(),
        document,
        rows,
    )
}

fn set_token(rows: &mut [Accepted], role: &str, token: &str) {
    let row = rows
        .iter_mut()
        .find(|r| r.quantity == format!("geo_test_{role}"))
        .unwrap();
    row.token = token.into();
    row.value = parse_token(token).unwrap();
}

fn q(n: i128, d: i128) -> ExactQty {
    ExactQty::new(n, d).unwrap()
}

#[test]
fn cited_three_metal_two_deck_known_answer_retains_the_full_source_population() {
    let (document, rows) = fixture();
    let report = run(&document, &rows).unwrap();
    let decks = &report.receipt().summary().decks;
    // 100 + 10000*4/2000 + 1000*20/2000 = 130.
    // 100 + 10000*5/2500 + 1000*30/2500 = 132.
    assert_eq!(decks[0].total_geo_oz, q(130, 1));
    assert_eq!(decks[1].total_geo_oz, q(132, 1));
    assert_eq!(decks[1].difference_from_reference_oz, q(2, 1));
    assert_eq!(decks[0].contributions.len(), 3);
    assert_eq!(report.receipt().inputs().len(), 6);
    assert_eq!(report.readings.len(), 9);
    assert_eq!(report.receipt().claim().evidence, EvidenceClass::ISSUER);
    assert!(report.receipt().claim().confidentiality().is_public());
    assert!(report.to_json().contains("\"raw_token\":\"100.0\""));
    assert!(report.to_json().contains("\"printed_step\":\"1/10\""));
    assert!(report.to_markdown().contains("reader_a, reader_b"));
    assert!(report.to_markdown().contains("Definitions"));
    assert!(report.to_markdown().contains(&document.sha256));

    let mut reordered = rows.clone();
    reordered.reverse();
    for row in &mut reordered {
        row.readers.reverse();
    }
    let reordered = run(&document, &reordered).unwrap();
    assert_eq!(report.to_json(), reordered.to_json());
    assert_eq!(report.to_markdown(), reordered.to_markdown());
}

#[test]
fn decimal_unit_scales_are_exact_and_original_precision_is_retained() {
    let (document, rows) = fixture();
    let original = run(&document, &rows).unwrap();
    for (role, unit, token, scale) in [
        ("gold_produced", "koz", "0.1000", q(1000, 1)),
        ("gold_produced", "Moz", "0.0001000", q(1000000, 1)),
        ("copper_produced", "klb", "10.000", q(1000, 1)),
        ("copper_produced", "Mlb", "0.010000", q(1000000, 1)),
        ("silver_produced", "koz", "1.000", q(1000, 1)),
    ] {
        let mut changed = rows.clone();
        set_token(&mut changed, role, token);
        changed
            .iter_mut()
            .find(|r| r.quantity == format!("geo_test_{role}"))
            .unwrap()
            .unit = unit.into();
        let scaled = run(&document, &changed).unwrap();
        assert_eq!(scaled.receipt().summary(), original.receipt().summary());
        assert_ne!(scaled.digest(), original.digest());
        let reading = scaled
            .readings
            .iter()
            .find(|r| r.accepted.quantity == format!("geo_test_{role}"))
            .unwrap();
        assert_eq!(reading.scale, scale);
        assert_eq!(
            reading.normalized_step,
            if role == "gold_produced" {
                q(1, 10)
            } else {
                q(1, 1)
            }
        );
        assert!(scaled.to_json().contains(&format!("\"unit\":\"{unit}\"")));
    }
}

#[test]
fn source_changes_move_results_and_point_preserving_metadata_moves_the_binding_digest() {
    let (document, rows) = fixture();
    let original = run(&document, &rows).unwrap();
    let mut changed = rows.clone();
    set_token(&mut changed, "gold_produced", "120.0");
    let amount = run(&document, &changed).unwrap();
    assert_eq!(amount.receipt().summary().decks[0].total_geo_oz, q(150, 1));
    assert_ne!(amount.receipt().digest(), original.receipt().digest());
    assert_ne!(amount.digest(), original.digest());

    let mut changed = rows.clone();
    set_token(&mut changed, "comparison_silver_price", "31.0");
    assert_eq!(
        run(&document, &changed).unwrap().receipt().summary().decks[1].total_geo_oz,
        q(662, 5)
    );

    for kind in 0..3 {
        let mut changed = rows.clone();
        match kind {
            0 => set_token(&mut changed, "gold_produced", "100.00"),
            1 => changed[0].readers[1] = "reader_c".into(),
            _ => {
                changed[0].basis = changed[0].basis.replace(
                    "definition_col=Basis",
                    "definition_col=Other cited definition",
                );
            }
        }
        let bound = run(&document, &changed).unwrap();
        assert_eq!(
            bound.receipt().summary().decks[0].total_geo_oz,
            original.receipt().summary().decks[0].total_geo_oz
        );
        assert_ne!(bound.digest(), original.digest());
    }
    let mut changed_document = document.clone();
    changed_document
        .published_at_basis
        .push_str("; alternate date evidence");
    assert_ne!(
        run(&changed_document, &rows).unwrap().digest(),
        original.digest()
    );
}

#[test]
fn missing_duplicate_foreign_and_reused_source_roles_refuse() {
    let (document, rows) = fixture();
    for omitted in 0..rows.len() {
        let missing: Vec<_> = rows
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != omitted)
            .map(|(_, row)| row.clone())
            .collect();
        assert_eq!(run(&document, &missing).unwrap_err().code, "FMINE-REF-201");
    }
    for kind in 0..4 {
        let mut changed = rows.clone();
        match kind {
            0 => changed[1].quantity = changed[0].quantity.clone(),
            1 => changed[0].quantity = "other_series_gold_produced".into(),
            2 => changed[0].quantity = "geo_test_gold_sold".into(),
            _ => changed[1].locator = changed[0].locator.clone(),
        }
        assert!(run(&document, &changed).is_err());
    }
    let changed: Vec<_> = rows
        .iter()
        .cloned()
        .map(|mut row| {
            row.basis = row
                .basis
                .replace("metals=gold,copper,silver", "metals=gold,copper");
            row
        })
        .collect();
    assert_eq!(run(&document, &changed).unwrap_err().code, "FMINE-REF-201");
}

#[test]
fn source_identity_reader_context_and_unit_changes_are_never_silently_repaired() {
    let (document, rows) = fixture();
    for kind in 0..16 {
        let mut changed = rows.clone();
        match kind {
            0 => changed[0].token = "101.0".into(),
            1 => changed[0].doc_sha256 = "34".repeat(32),
            2 => changed[0].locator.doc = "another.pdf".into(),
            3 => changed[0].locator.page = 4,
            4 => changed[0].readers.truncate(1),
            5 => changed[0].readers[1] = changed[0].readers[0].clone(),
            6 => {
                changed[0].basis = changed[0]
                    .basis
                    .replace("subject=example_mine", "subject=other")
            }
            7 => {
                changed[0].basis = changed[0]
                    .basis
                    .replace("definition_page=2", "definition_page=4")
            }
            8 => {
                changed[0].basis = changed[0]
                    .basis
                    .replace("population=declared company metals;", "")
            }
            9 => changed[0].basis.push_str(";currency=USD"),
            10 => changed[0].basis.push_str(";unknown=assumed"),
            11 => changed[0].period = "2026Q2".into(),
            12 => changed[0].unit = "lb".into(),
            13 => changed[1].unit = "kt".into(),
            14 => changed[4].unit = "USD/oz".into(),
            _ => changed[3].unit = "CAD/oz".into(),
        }
        assert!(run(&document, &changed).is_err(), "mutation {kind}");
    }
    let mut changed = rows.clone();
    set_token(&mut changed, "gold_produced", "100 - 120");
    assert_eq!(run(&document, &changed).unwrap_err().code, "FMINE-REF-208");
}

#[test]
fn publication_and_numeric_domains_refuse_without_clamping() {
    let (document, rows) = fixture();
    let mut early = document.clone();
    early.published_at = "2026-06-29".into();
    assert_eq!(run(&early, &rows).unwrap_err().code, "FMINE-REF-108");
    let mut invalid = document.clone();
    invalid.published_at_basis = "INFERENCE: assumed publication date".into();
    assert_eq!(run(&invalid, &rows).unwrap_err().code, "FMINE-REF-201");
    invalid = document.clone();
    invalid.kind = "investor_deck".into();
    assert_eq!(run(&invalid, &rows).unwrap_err().code, "FMINE-REF-201");

    for (role, token) in [
        ("gold_produced", "-1"),
        ("reference_gold_price", "0"),
        ("comparison_copper_price", "-5"),
    ] {
        let mut changed = rows.clone();
        set_token(&mut changed, role, token);
        assert_eq!(run(&document, &changed).unwrap_err().code, "FMINE-REF-109");
    }
    let mut zero = rows.clone();
    set_token(&mut zero, "gold_produced", "0.0");
    assert_eq!(
        run(&document, &zero).unwrap().receipt().summary().decks[0].total_geo_oz,
        q(30, 1)
    );

    let mut large = rows.clone();
    set_token(&mut large, "gold_produced", &i128::MAX.to_string());
    large[0].unit = "Moz".into();
    assert_eq!(run(&document, &large).unwrap_err().code, "FMINE-REF-207");
}

#[test]
fn excluded_metals_and_ownership_are_explicit_and_synthetic_inputs_never_upgrade() {
    let (document, rows) = fixture();
    let mut bounded: Vec<_> = rows
        .into_iter()
        .filter(|r| !r.quantity.contains("silver"))
        .collect();
    for row in &mut bounded {
        row.basis = row
            .basis
            .replace("metals=gold,copper,silver", "metals=gold,copper")
            .replace(
                "ownership=full",
                "ownership=attributable;ownership_share=1/2",
            );
    }
    let result = run(&document, &bounded).unwrap();
    assert_eq!(
        result.receipt().summary().excluded_metals,
        vec![Metal::Silver]
    );
    assert_eq!(result.receipt().summary().decks[0].total_geo_oz, q(120, 1));
    assert_eq!(
        result.receipt().summary().scope.ownership,
        Ownership::Attributable { share: q(1, 2) }
    );

    let synthetic = evaluate(
        "synthetic",
        "geo_test",
        period("2026H1").unwrap(),
        &document,
        &bounded,
    )
    .unwrap();
    assert_eq!(synthetic.receipt().claim().evidence, EvidenceClass::Assumed);
    assert!(!synthetic.receipt().claim().confidentiality().is_public());
    for row in &mut bounded {
        row.basis = row
            .basis
            .replace("ownership_share=1/2", "ownership_share=2");
    }
    assert_eq!(run(&document, &bounded).unwrap_err().code, "FMINE-REF-105");
}
